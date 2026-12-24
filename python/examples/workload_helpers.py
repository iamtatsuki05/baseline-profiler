"""Local dependency used to demonstrate recorded definition navigation."""


def transform(value):
    return (value * value + 17) % 101


def score_batch(values):
    return sum(transform(value) for value in values)
