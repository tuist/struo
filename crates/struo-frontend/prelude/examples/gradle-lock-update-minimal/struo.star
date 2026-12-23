gradle_dependencies(
    name = "deps",
    srcs = ["platform.module", "gradle/verification-metadata.xml"],
    configuration_attributes = {
        "compileClasspath": {"org.gradle.category": "platform", "org.gradle.usage": "java-api"},
    },
    lock_mode = "update",
    lock_proposal = True,
    module_metadata = {"dev.example:platform:1.0": "platform.module"},
    requirements = {"compileClasspath": ["dev.example:platform:1.0"]},
)
