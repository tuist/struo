def tests():
    apple_test_bundle(
        name = "AppTests",
        srcs = ["AppTests/Sources/*.swift"],
        labels = ["swift-testing"],
        platform = "macos",
        swift_testing = True,
    )

directory("tests", tests)
