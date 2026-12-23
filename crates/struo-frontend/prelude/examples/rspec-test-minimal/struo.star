rspec_test(
    name = "tests",
    srcs = ["spec/**/*_spec.rb"],
    env_inherit = ["GEM_HOME", "GEM_PATH"],
)
