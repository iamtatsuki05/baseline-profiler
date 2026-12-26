use std::{collections::BTreeMap, error::Error, fs, time::Instant};
use tch::{Cuda, Device, Kind, Tensor, no_grad};
const B: i64 = 4;
const T: i64 = 128;
struct Model {
    w: BTreeMap<String, Tensor>,
}
impl Model {
    fn get(&self, key: &str) -> &Tensor {
        &self.w[key]
    }
    fn norm(&self, x: &Tensor, key: &str) -> Tensor {
        x.layer_norm(
            [768],
            Some(self.get(&format!("{key}.weight"))),
            Some(self.get(&format!("{key}.bias"))),
            1e-5,
            false,
        )
    }
    fn linear(&self, x: &Tensor, key: &str) -> Tensor {
        x.matmul(self.get(&format!("{key}.weight"))) + self.get(&format!("{key}.bias"))
    }
    fn forward(&self, ids: &Tensor) -> Tensor {
        let pos = Tensor::arange(T, (Kind::Int64, Device::Cuda(0)));
        let mut x = Tensor::embedding(self.get("wte.weight"), ids, -1, false, false)
            + Tensor::embedding(self.get("wpe.weight"), &pos, -1, false, false).unsqueeze(0);
        let mask = Tensor::ones([T, T], (Kind::Bool, Device::Cuda(0))).triu(1);
        for layer in 0..12 {
            let p = format!("h.{layer}");
            let qkv = self
                .linear(
                    &self.norm(&x, &format!("{p}.ln_1")),
                    &format!("{p}.attn.c_attn"),
                )
                .split(768, -1);
            let split = |z: &Tensor| z.view([B, T, 12, 64]).transpose(1, 2);
            let (q, k, v) = (split(&qkv[0]), split(&qkv[1]), split(&qkv[2]));
            let scores = (q.matmul(&k.transpose(-2, -1)) / 8.0)
                .masked_fill(&mask, f64::NEG_INFINITY)
                .softmax(-1, Kind::Float);
            let a = scores
                .matmul(&v)
                .transpose(1, 2)
                .contiguous()
                .view([B, T, 768]);
            x = &x + self.linear(&a, &format!("{p}.attn.c_proj"));
            let a = self
                .linear(
                    &self.norm(&x, &format!("{p}.ln_2")),
                    &format!("{p}.mlp.c_fc"),
                )
                .gelu("tanh");
            x = &x + self.linear(&a, &format!("{p}.mlp.c_proj"));
        }
        self.norm(&x, "ln_f")
            .matmul(&self.get("wte.weight").transpose(0, 1))
    }
    fn loss(&self, ids: &Tensor) -> (Tensor, Tensor) {
        let logits = self.forward(ids);
        let loss = logits
            .narrow(1, 0, T - 1)
            .contiguous()
            .view([-1, 50257])
            .cross_entropy_for_logits(&ids.narrow(1, 1, T - 1).contiguous().view([-1]));
        (loss, logits.select(1, T - 1))
    }
    #[inline(never)]
    fn step(&mut self, ids: &Tensor, train: bool) -> (Tensor, Tensor) {
        if !train {
            return no_grad(|| self.loss(ids));
        }
        for w in self.w.values_mut() {
            w.zero_grad();
        }
        let (loss, logits) = self.loss(ids);
        loss.backward();
        no_grad(|| {
            for w in self.w.values_mut() {
                let g = w.grad();
                assert!(g.defined());
                let new = &*w - g * 1e-5;
                w.copy_(&new);
            }
        });
        (loss.detach(), logits.detach())
    }
}
fn main() -> Result<(), Box<dyn Error>> {
    let a: Vec<_> = std::env::args().collect();
    if a.len() == 2 && a[1] == "--build-check" {
        println!("prof-gpt2 linked");
        return Ok(());
    }
    if a.len() != 4 || !matches!(a[3].as_str(), "inference" | "train") {
        return Err("usage: prof-gpt2 model.safetensors ids.json inference|train".into());
    }
    if !Cuda::is_available() {
        return Err("CUDA required".into());
    }
    tch::set_num_threads(4);
    tch::manual_seed(42);
    let ids: Vec<i64> = serde_json::from_slice(&fs::read(&a[2])?)?;
    if ids.len() != 512 || ids.iter().any(|i| !(0..50257).contains(i)) {
        return Err("expected 512 valid GPT-2 token IDs".into());
    }
    let ids = Tensor::from_slice(&ids)
        .view([B, T])
        .to_device(Device::Cuda(0));
    let mut expected = BTreeMap::from([
        ("wte.weight".to_owned(), vec![50257, 768]),
        ("wpe.weight".to_owned(), vec![1024, 768]),
        ("ln_f.weight".to_owned(), vec![768]),
        ("ln_f.bias".to_owned(), vec![768]),
    ]);
    for i in 0..12 {
        for (key, shape) in [
            ("ln_1.weight", vec![768]),
            ("ln_1.bias", vec![768]),
            ("ln_2.weight", vec![768]),
            ("ln_2.bias", vec![768]),
            ("attn.c_attn.weight", vec![768, 2304]),
            ("attn.c_attn.bias", vec![2304]),
            ("attn.c_proj.weight", vec![768, 768]),
            ("attn.c_proj.bias", vec![768]),
            ("mlp.c_fc.weight", vec![768, 3072]),
            ("mlp.c_fc.bias", vec![3072]),
            ("mlp.c_proj.weight", vec![3072, 768]),
            ("mlp.c_proj.bias", vec![768]),
        ] {
            expected.insert(format!("h.{i}.{key}"), shape);
        }
    }
    let train = a[3] == "train";
    let mut model = Model { w: BTreeMap::new() };
    let mut lm_head = None;
    for (name, tensor) in Tensor::read_safetensors(&a[1])? {
        let key = name
            .strip_prefix("transformer.")
            .unwrap_or(&name)
            .to_owned();
        // Older GPT-2 exports persist the causal mask alongside learned weights.
        if key.ends_with(".attn.bias") && (0..12).any(|i| key == format!("h.{i}.attn.bias")) {
            if tensor.size() != [1, 1, 1024, 1024] {
                return Err("invalid GPT-2 attention mask".into());
            }
            continue;
        }
        if key == "lm_head.weight" {
            lm_head = Some(tensor);
            continue;
        }
        let shape = expected
            .remove(&key)
            .ok_or_else(|| format!("unexpected weight {key}"))?;
        if tensor.size() != shape {
            return Err(format!("invalid shape {key}").into());
        }
        model.w.insert(
            key,
            tensor
                .to_device(Device::Cuda(0))
                .to_kind(Kind::Float)
                .set_requires_grad(train),
        );
    }
    if !expected.is_empty() {
        return Err(format!("missing weights {:?}", expected.keys()).into());
    }
    if let Some(head) = lm_head {
        if head.size() != [50257, 768]
            || !head
                .to_device(Device::Cuda(0))
                .equal(model.get("wte.weight"))
        {
            return Err("checkpoint lm_head is not tied to token embeddings".into());
        }
    }
    let before = model.get("h.0.mlp.c_fc.weight").detach().copy();
    let initial: Vec<_> = model.w.values().map(|w| w.detach().copy()).collect();
    let (reference, initial_logits) = no_grad(|| model.loss(&ids));
    let loss_before = reference.double_value(&[]);
    let reference_logits: Vec<f32> = Vec::<f32>::try_from(
        initial_logits
            .get(0)
            .narrow(0, 0, 16)
            .to_device(Device::Cpu),
    )?;
    for _ in 0..5 {
        let _ = model.step(&ids, train);
    }
    no_grad(|| {
        for (w, saved) in model.w.values_mut().zip(initial) {
            w.copy_(&saved);
            w.zero_grad();
        }
    });
    Cuda::synchronize(0);
    let start = Instant::now();
    let mut losses = Vec::new();
    let mut last = None;
    for _ in 0..24 {
        let (l, o) = model.step(&ids, train);
        losses.push(l);
        last = Some(o);
    }
    Cuda::synchronize(0);
    let elapsed = start.elapsed().as_secs_f64();
    let losses: Vec<f32> = Vec::<f32>::try_from(Tensor::stack(&losses, 0).to_device(Device::Cpu))?;
    if !losses.iter().all(|v| v.is_finite()) {
        return Err("nonfinite loss".into());
    }
    let delta = (model.get("h.0.mlp.c_fc.weight") - &before)
        .abs()
        .max()
        .double_value(&[]);
    if (train && delta <= 0.0) || (!train && delta != 0.0) {
        return Err("unexpected parameter update".into());
    }
    let (after, _) = no_grad(|| model.loss(&ids));
    let loss_after = after.double_value(&[]);
    if !loss_before.is_finite() || !loss_after.is_finite() || !delta.is_finite() {
        return Err("invalid model output".into());
    }
    let tokens: Vec<i64> =
        Vec::<i64>::try_from(last.unwrap().argmax(-1, false).to_device(Device::Cpu))?;
    println!(
        "{}",
        serde_json::json!({
            "mode": a[3],
            "compute_wall_s": elapsed,
            "steps": 24,
            "warmup": 5,
            "batch": B,
            "length": T,
            "losses": losses,
            "loss_before": loss_before,
            "loss_after": loss_after,
            "reference_logits": reference_logits,
            "weight_delta_max": delta,
            "next_token_ids": tokens,
            "tokens_per_s": 24.0 * (B * T) as f64 / elapsed,
            "optimizer": if train { "SGD lr=1e-5" } else { "none" },
            "dropout": 0.0,
            "dtype": "float32",
            "tied_lm_head": true,
            "activation": "gelu_tanh"
        })
    );
    Ok(())
}
