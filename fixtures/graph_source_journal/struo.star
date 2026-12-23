load("rules.star", "journal_seed")

modules(
    paths = ["rules.star"],
)

journal_seed(
    name = "seed",
)
