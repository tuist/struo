from money import cents


def test_zero():
    assert cents(0) == 0


def test_two():
    assert cents(2) == 200
