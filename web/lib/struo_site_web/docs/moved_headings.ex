defmodule StruoSiteWeb.Docs.MovedHeadings do
  @moduledoc """
  Where sections went when a page was split, merged or reworded.

  A server never sees the part of an address after `#`, so the browser looks it
  up: see `DocsContentHook`. Each page lists the old headings that links can
  still name on it, including those of pages that now redirect to it. A
  destination that starts with `#` is on the same page. Headings that aren't
  listed leave the reader at the top of the page.
  """

  @modules "reference/modules"

  @split_modules %{
    "schema" =>
      ~w(a-resolver-that-only-returns-attributes attributes dependency-roles
      generated-sources start-before-dependencies-finish starter-examples tool-requirements verbs),
    "context" => ~w(report-a-failure selected-execution-context),
    "actions" => ~w(build-long-command-lines let-the-compiler-report-its-inputs
      name-and-describe-actions outputs-and-paths read-only-commands release-an-output-early
      reserve-memory-and-cpu run-a-command sandboxes-and-network-access
      share-a-machine-between-commands),
    "file-actions" =>
      ~w(archives downloads file-actions get-source-from-git look-up-changing-data),
    "providers" => ~w(apple-generated-files artifact-providers container-images executables
      swift-package-plugin transitive-sets values-from-built-in-kinds),
    "host-functions" => ~w(check-out-a-repository-while-loading decode-and-encode-data
      find-source-files keep-the-result-of-a-slow-command lock-a-shared-directory
      platform-environment-and-tools read-files-and-directories run-a-discovery-command
      work-with-text-addresses-and-digests),
    "tests" => ~w(portable-test-runs write-the-results),
    "loops" => ~w(agents conditions-in-a-steps-list effects-and-commands github results steps),
    "secrets" => ~w(secrets-in-actions),
    "resolvers" => ~w(attributes-struo-reads give-each-dependent-its-own-target
      pin-dependencies-with-struo-lock what-a-resolver-returns),
    "native-projects" => ~w(choosing-an-entry-point),
    "deferred" => ~w(queries-and-deferred-graphs read-a-file-from-the-command-that-wrote-it
      the-deferred-callback),
    "local-state" => ~w(fill-the-state-before-the-first-edit share-results-before-using-state
      where-state-works),
    "toolchains" => ~w(declare-a-toolchain-family),
    "helpers" => ~w(go-requirement-previews javascript-resolution-callbacks
      javascript-workspace-builds swift-package-selection-callbacks)
  }

  @headings %{
    @modules =>
      for(
        {page, headings} <- @split_modules,
        heading <- headings,
        into: %{
          "actions" => "#{@modules}/actions",
          "bind-tools-to-native-consumers" =>
            "reference/prelude/system_dependency#use-it-in-your-own-kind",
          "build-a-frozen-derivation-on-a-remote-worker" =>
            "reference/prelude/nix_closure#build-it",
          "deferred-action-planning" => "#{@modules}/deferred#declare-actions-during-a-build",
          "deferred-graph-discovery-experimental" =>
            "#{@modules}/deferred#add-targets-during-a-build-experimental",
          "dependency-resolver-contract" => "#{@modules}/resolvers",
          "explicit-source-publication" =>
            "#{@modules}/resolvers#propose-changes-to-source-files",
          "external-rule-assimilation" => "#{@modules}/schema#adapt-a-rule-from-another-tool",
          "fresh-inventory-and-coverage-selection" =>
            "#{@modules}/tests#list-tests-and-select-them-by-coverage",
          "helpers-from-built-in-kinds" => "#{@modules}/helpers",
          "host-globals" => "#{@modules}/host-functions",
          "implementation-context" => "#{@modules}/context",
          "isolated-supplied-source-evaluation" => "#{@modules}/evaluation",
          "lint-target-kinds" => "#{@modules}/linting",
          "loading-project-modules" => "#load-a-module",
          "local-execution-state" => "#{@modules}/local-state",
          "loops" => "#{@modules}/loops",
          "native-project-discovery-contract" => "#{@modules}/native-projects",
          "providers" => "#{@modules}/providers",
          "resolvers-can-report-selected-dependencies" =>
            "#{@modules}/resolvers#report-the-packages-a-build-uses",
          "schedule-missing-prerequisites-with-a-frozen-graph" =>
            "reference/prelude/nix_closure#save-the-dependency-graph",
          "script-backed-test-target-kinds" => "#{@modules}/tests",
          "secrets" => "#{@modules}/secrets",
          "secrets-1" => "#{@modules}/loops#secrets",
          "system-dependencies" => "reference/prelude/system_dependency#use-it-in-your-own-kind",
          "target-kind-schema" => "#{@modules}/schema",
          "toolchains-with-committed-facts" => "#{@modules}/toolchains"
        },
        do: {heading, "#{@modules}/#{page}##{heading}"}
      ),
    "reference/modules/linting" => %{
      "choose-an-integration-shape" => "#what-a-lint-kind-returns",
      "convert-a-native-report" => "#convert-another-format",
      "declare-the-target" => "#a-complete-example",
      "define-a-complete-lint-target-kind" => "#a-complete-example",
      "invoke-a-native-portable-reporter-directly" => "#run-a-linter-that-writes-sarif",
      "validate-the-integration" => "#check-your-kind",
      "checklist" => "#check-your-kind"
    },
    "reference/infrastructure/cache" => %{
      "bazel-layout" => "reference/infrastructure/cache/reapi#bazel-http-layout",
      "digest-mappings" => "reference/infrastructure/cache/reapi#find-content-by-struos-digest",
      "discovery-and-tenant-isolation" =>
        "reference/infrastructure/cache/reapi#sign-in-and-instances",
      "existing-reapi-transport" => "reference/infrastructure/cache/reapi",
      "failure-and-retention" => "#failures",
      "http-cache-layout" => "reference/infrastructure/cache/http",
      "object-storage-layout" => "reference/infrastructure/cache/object-storage",
      "optional-batched-availability" =>
        "reference/infrastructure/cache/http#check-many-entries-at-once",
      "provider-neutral-operations" => "#operations",
      "struos-http-server" => "reference/infrastructure/cache/http#what-struo-cache-serve-does",
      "transfer-behavior" => "reference/infrastructure/cache/reapi#transfers"
    },
    "reference/infrastructure/execution" => %{
      "acceptance-checks" => "#test-the-adapter",
      "environment-and-policy-enforcement" => "#refuse-what-you-cant-do",
      "input-and-output-safety" => "#check-what-comes-back",
      "ownership-cancellation-and-cleanup" => "#never-leave-a-machine-behind",
      "prepared-command" => "#what-the-adapter-receives",
      "resource-and-transfer-budgets" => "#stay-within-limits",
      "service-operations" => "#what-your-service-must-offer"
    },
    "reference/infrastructure/providers" => %{
      "handoff-checklist" => "#before-customers-use-it",
      "make-onboarding-optional-and-explicit" => "#set-up-projects-for-your-customers",
      "validate-a-cache-without-a-local-false-positive" =>
        "#test-the-cache-from-a-second-computer"
    },
    "reference/manifest" => %{
      "run-toolchain-actions-remotely" =>
        "#{@modules}/toolchains#run-toolchain-actions-on-workers",
      "tuist-settings" => "guide/infrastructure/tuist#settings"
    },
    "reference/prelude" => %{
      "android-target-kinds" => "#android",
      "apple-target-kinds" => "#apple",
      "blood-target-kinds" => "#blood",
      "c-target-kinds" => "#c-and-c",
      "cmake-target-kinds" => "#c-and-c",
      "container-target-kinds" => "#containers",
      "core-target-kinds" => "#files-scripts-and-groups",
      "dart-target-kinds" => "#dart",
      "elixir-target-kinds" => "#elixir",
      "github-actions-target-kinds" => "#github-actions",
      "go-target-kinds" => "#go",
      "javascript-target-kinds" => "#javascript",
      "kotlin-target-kinds" => "#kotlin-java-and-gradle",
      "python-target-kinds" => "#python-ruby-and-shell-tests",
      "react-native-target-kinds" => "#react-native",
      "ruby-target-kinds" => "#python-ruby-and-shell-tests",
      "rust-target-kinds" => "#rust",
      "shell-test-target-kinds" => "#python-ruby-and-shell-tests",
      "swift-target-kinds" => "#swift-packages",
      "xcode-target-kinds" => "#apple",
      "zig-target-kinds" => "#zig"
    },
    "guide/graph/rust" => %{
      "build-scripts-that-read-files-outside-their-package" =>
        "guide/graph/rust/build-scripts#build-scripts-that-read-files-outside-their-package",
      "build-scripts-that-read-sibling-packages" =>
        "guide/graph/rust/build-scripts#build-scripts-that-read-sibling-packages",
      "choose-a-codegen-backend" => "guide/graph/rust/incremental#choose-a-codegen-backend",
      "declare-a-library-binary-and-test" =>
        "guide/graph/rust/targets#declare-a-library-binary-and-test",
      "declare-targets" => "guide/graph/rust/targets",
      "import-a-checked-dependency-snapshot" =>
        "guide/graph/rust/targets#import-a-checked-dependency-snapshot",
      "local-incremental-compilation" => "guide/graph/rust/incremental",
      "produce-native-mobile-libraries" =>
        "guide/graph/rust/targets#share-a-library-between-apple-and-android-apps",
      "use-crates-from-targets-you-declare" =>
        "guide/graph/rust/targets#use-crates-from-targets-you-declare",
      "use-named-dependency-roles" => "guide/graph/rust/targets#use-named-dependency-roles",
      "what-rebuilds-a-crate" => "guide/graph/rust/build-scripts#what-rebuilds-a-crate",
      "work-with-build-scripts" => "guide/graph/rust/build-scripts"
    },
    "guide/sdk/javascript" =>
      for(
        heading <-
          ~w(across-tabs browser-cache browser-execution build-a-graph-in-the-browser gitlab-pipelines oauth2-login
          remote-execution-in-the-browser),
        into: %{},
        do: {heading, "guide/sdk/javascript/browser##{heading}"}
      ),
    "guide/sdk/c" => %{"action-results-and-statistics" => "#action-keys-and-results"},
    "guide/tools" => %{
      "build-without-installing-rust" => "guide/graph/rust#build-without-installing-rust",
      "cargo" => "guide/graph/rust/build-scripts#give-one-crate-a-library",
      "declare-a-program" => "#use-a-tool-in-a-script",
      "declare-the-package-once" => "#use-a-package-from-nixpkgs",
      "get-a-library" => "#use-a-package-from-nixpkgs",
      "get-a-program-from-another-site" => "#get-a-tool-from-another-site",
      "get-a-program-from-github" => "#get-a-tool-from-github",
      "give-one-crate-a-library" => "guide/graph/rust/build-scripts#give-one-crate-a-library",
      "know-what-the-script-can-still-see" => "#scripts-only-see-the-tools-they-declare",
      "programs-from-github-releases" => "#get-a-tool-from-github",
      "programs-from-other-sites" => "#get-a-tool-from-another-site",
      "run-an-npm-command" => "#use-nodejs-and-npm-commands-in-a-script",
      "shell-scripts" => "#use-a-tool-in-a-script",
      "write-the-script-for-a-closed-environment" => "#scripts-only-see-the-tools-they-declare",
      "xcode" => "guide/graph/apple/xcode#give-a-phase-a-tool-or-library"
    },
    "guide/syntax" => %{
      "choose-values-by-configuration" => "#choose-a-value-for-each-platform",
      "configure-the-workspace" => "#change-the-projects-settings",
      "depend-on-other-targets" => "#use-one-target-in-another",
      "edit-the-file-from-a-tool" => "#let-a-tool-edit-the-file",
      "give-each-directory-its-targets" => "#split-the-file",
      "keep-bazel-macro-idioms" => "reference/manifest#functions-from-bazel",
      "repeat-and-decide" => "#write-a-function-when-targets-look-alike",
      "reuse-declarations-with-macros" => "#write-a-function-when-targets-look-alike",
      "split-a-large-file" => "#split-the-file",
      "start-with-one-target" => "#declare-a-target"
    },
    "guide/scripted" => %{
      "add-remote-caching-and-execution" => "#share-results-between-computers",
      "cache-a-script-you-already-have" => "#describe-what-a-script-reads-and-writes",
      "connect-dependent-scripts" => "#connect-scripts",
      "connect-the-script-to-other-targets" => "#use-a-script-from-a-target",
      "describe-every-relevant-input" => "#list-everything-that-changes-the-result",
      "script-inputs-and-outputs" => "#describe-what-a-script-reads-and-writes",
      "supported-headers" => "reference/prelude/script_file#script-headers",
      "use-another-script-runtime" => "#write-scripts-in-any-language"
    },
    "guide/loops" => %{
      "add-a-second-opinion" => "guide/loops/agents#add-a-second-opinion",
      "ask-a-person-along-the-way" => "#run-it-until-it-has-a-question",
      "leave-the-merge-to-a-person" => "guide/loops/agents#leave-the-merge-to-a-person",
      "let-an-agent-try-until-the-tests-pass" =>
        "guide/loops/agents#let-an-agent-try-until-the-tests-pass",
      "let-an-agents-answer-change-the-path" => "guide/loops/agents",
      "run-the-loop" => "#run-it-until-it-has-a-question",
      "run-the-tests-and-ask-a-person" => "#run-it-until-it-has-a-question",
      "what-an-agent-can-reach" => "guide/loops/agents#know-what-an-agent-can-reach",
      "write-your-first-loop" => "#write-the-routine-down"
    },
    "guide/memory/evidence" => %{
      "find-reviews-that-went-stale" => "#find-the-stale-ones",
      "know-whether-a-review-still-applies" => "#what-a-review-covers",
      "location" => "#read-a-record",
      "query-action-evidence" => "#filter-evidence-by-subject",
      "run-and-query-an-action" => "#see-what-ran",
      "share-reviews-from-ci" => "#bring-reviews-from-ci",
      "why-reviews-go-stale" => "#what-a-review-covers"
    },
    "guide/security/secrets" => %{
      "access-records" => "#see-which-steps-used-a-secret",
      "find-the-records-on-your-computer" => "#where-records-go",
      "how-struo-keeps-credentials-safe" => "#rules-struo-enforces",
      "set-it-up" => "#give-a-secret-to-a-script"
    },
    "guide/harness" => %{
      "connect-struo" => "#set-it-up-yourself",
      "decide-what-the-agent-may-do" => "#decide-what-it-may-do",
      "tell-the-agent-when-to-use-it" => "#make-it-a-habit",
      "what-agents-can-do" => "#ask-it-for-something"
    },
    "guide/infrastructure/triggers/ci" => %{
      "protect-the-rules" => "#keep-the-setup-safe",
      "approve-the-triggers" => "#buildkite",
      "install-the-generator" => "#buildkite",
      "start-it-from-buildkite" => "#buildkite"
    },
    "guide/infrastructure/artifacts" => %{
      "build-artifacts" => "#declare-an-artifact",
      "publication-service-contract" => "reference/infrastructure/artifacts"
    },
    "guide/ci" => %{
      "check-that-sharing-works" => "#give-ci-access",
      "run-struo-in-a-workflow" => "#run-struo-in-a-job",
      "use-struo-in-ci" => "#run-struo-in-a-job"
    },
    "guide/language" => %{
      "how-you-write-it" => "#its-starlark",
      "loops-what-to-do-and-when-to-stop" => "#decide-what-happens-next-in-a-loop",
      "the-graph-what-exists" => "#connect-work-in-a-graph"
    },
    "guide/graph/testing" => %{
      "add-selection-to-a-project-module" => "#use-a-runner-struo-doesnt-know",
      "inspect-retained-case-evidence" => "#inspect-retained-results",
      "read-results-from-a-tool" => "#read-results-from-a-program",
      "run-tests" => "#run-your-first-tests"
    },
    "guide/graph/linting" => %{
      "read-findings-from-a-tool" => "#read-findings-from-a-program"
    },
    "guide/graph/cmake" => %{
      "declare-the-build-boundary" => "#describe-what-one-build-reads-and-writes",
      "import-the-logical-graph" => "#query-a-project-without-running-cmake",
      "refresh-the-snapshot" => "#keep-the-description-up-to-date"
    },
    "guide/graph/apple" => %{
      "start-from-an-existing-project" => "guide/graph/apple/xcode#start-from-an-existing-project"
    },
    "guide/graph/apple/xcode" => %{"build-xcode-projects" => "#build-and-test"},
    "guide/graph/ecosystems" => %{
      "find-your-project-type" => "#projects-struo-reads-without-new-files",
      "resolve-third-party-dependencies-in-the-graph" =>
        "#keep-managing-dependencies-as-you-do-today"
    },
    "guide/graph/containers" => %{
      "build-a-native-image" => "#build-an-image-without-a-dockerfile"
    },
    "guide/graph/dart" => %{"migration-limits" => "#check-that-your-project-fits"},
    "guide/graph/android" => %{"declare-one-application-graph" => "#declare-targets"},
    "guide/why" => %{"build-systems-ask-you-to-start-over" => "#keep-the-projects-you-have"}
  }

  # Most target kind pages once had a section for each of these.
  @kind_sections %{
    "providers" => "#providers-and-verbs",
    "verbs" => "#providers-and-verbs",
    "provider-and-verb" => "#providers-and-verbs",
    "verbs-and-outputs" => "#providers-and-verbs",
    "dependencies" => "#dependency-edges"
  }

  @doc "Old headings of a page, mapped to the address of the section that replaced each."
  def for_page("/docs/" <> page) do
    page = String.trim_trailing(page, "/")

    for {heading, to} <- Map.get(@headings, page, kind_sections(page)), into: %{} do
      {heading, address(page, to)}
    end
  end

  def for_page(_slug), do: %{}

  def pages, do: Map.keys(@headings)

  defp kind_sections("reference/prelude/" <> _), do: @kind_sections
  defp kind_sections(_page), do: %{}

  defp address(page, "#" <> _ = heading), do: "/docs/#{page}#{heading}"
  defp address(_page, to), do: "/docs/#{to}"
end
