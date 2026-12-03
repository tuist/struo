plugins { `java-library` }

repositories { mavenCentral() }

dependencies {
    api("g:public:1")
    implementation("g:internal:2")
    implementation("g:public:1")
    compileOnly("g:compile:3")
    compileOnlyApi("g:compile-api:4")
    runtimeOnly("g:runtime:5")
    testImplementation("g:test:6")
    testCompileOnly("g:test-compile:7")
    testRuntimeOnly("g:test-runtime:8")
}
