import json, pathlib, subprocess, sys
p = pathlib.Path(sys.argv[1])
meta = json.loads(subprocess.check_output(['ffprobe','-v','error','-show_streams','-show_format','-of','json',str(p)]))
video = [s for s in meta['streams'] if s['codec_type']=='video']
audio = [s for s in meta['streams'] if s['codec_type']=='audio']
duration = float(meta['format']['duration'])
assert len(video)==1 and not audio, 'Exactly one video stream and no audio required'
assert duration <=150 and duration>=60, duration
assert video[0]['width']==1920 and video[0]['height']==1080
assert video[0]['codec_name']=='h264'
summary={'file':p.name,'duration_seconds':duration,'width':1920,'height':1080,'codec':'h264','audio_streams':len(audio),'bytes':p.stat().st_size}
(p.parent/'video-verification.json').write_text(json.dumps(summary,indent=2)+'\n')
print(json.dumps(summary,indent=2))
