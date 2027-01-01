python_dependencies(name = "packages", requirements = ["pytest==8.4.2"])
pytest_test(name = "tests", srcs = ["money.py", "test_money.py"], packages = "packages")
