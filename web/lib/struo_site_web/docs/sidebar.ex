defmodule StruoSiteWeb.Docs.Sidebar do
  @moduledoc """
  Documentation navigation trees, top navigation, and footer.

  Each tab owns a tree of full `/docs/...` paths.

  A group may have its own page, the introduction to its section. The sidebar
  links the group's label to it instead of listing it as an item.
  """

  defmodule Item do
    @moduledoc false
    defstruct [:label, :slug, :url, :icon, :status, :status_note, items: []]
  end

  defmodule Group do
    @moduledoc false
    defstruct [:label, :slug, :icon, items: []]
  end

  @statuses %{
    experimental: %{
      label: "Experimental",
      badge: "attention",
      alert: "warning",
      description:
        "This support is still being built. Target kinds, attributes, and behavior may " <>
          "change between releases, and some projects won't load yet."
    },
    beta: %{
      label: "Beta",
      badge: "information",
      alert: "information",
      description:
        "This support works on the projects we test against, but few teams have run it on " <>
          "their own yet. It may disagree with the native build in cases we haven't seen."
    }
  }

  @doc """
  How mature a toolchain's or feature's support is, set per item with
  `status:`. Items without one are stable and show nothing. An item's
  `status_note:` replaces the status description on its page.
  """
  def status(key) when is_map_key(@statuses, key), do: Map.put(@statuses[key], :key, key)
  def status(_key), do: nil

  @doc "The sidebar item for a page when it carries a support status."
  def status_item(slug) do
    slug
    |> tab_for_slug()
    |> tree_for_tab()
    |> Enum.flat_map(&flatten_pages(&1.items))
    |> Enum.find(&(&1.slug == slug and &1.status != nil))
  end

  @provider_guide "/docs/reference/infrastructure/providers"

  @doc "Top navigation shown in the docs header."
  def tabs do
    [
      %{id: :guides, text: "Users", href: "/docs/guide"},
      %{id: :providers, text: "Providers", href: @provider_guide},
      %{id: :examples, text: "Examples", href: "/docs/examples"},
      %{id: :reference, text: "Reference", href: "/docs/reference"}
    ]
  end

  def groups, do: Enum.flat_map(tabs(), &tree_for_tab(&1.id))

  @doc "Footer text."
  def footer do
    %{message: "Released under an open-source license.", copyright: "Copyright © Tuist GmbH"}
  end

  @doc "Which tab (and therefore tree) a slug belongs to."
  def tab_for_slug("/docs/examples"), do: :examples
  def tab_for_slug("/docs/examples/" <> _), do: :examples
  def tab_for_slug(@provider_guide), do: :providers
  def tab_for_slug("/docs/reference"), do: :reference
  def tab_for_slug("/docs/reference/" <> _), do: :reference
  def tab_for_slug(_), do: :guides

  def tree_for_tab(:reference), do: reference_tree()

  def tree_for_tab(:examples) do
    [
      %Group{label: "All examples", icon: "bulb", slug: "/docs/examples"},
      %Group{
        label: "Scripts",
        icon: "file_text",
        items: [
          %Item{label: "Restore a cached file", slug: "/docs/examples/restore-a-file"},
          %Item{label: "Trace a script dependency", slug: "/docs/examples/script-dependency"},
          %Item{label: "Find a missing input", slug: "/docs/examples/missing-input"},
          %Item{label: "Pin a script's tool", slug: "/docs/examples/pin-a-tool"}
        ]
      },
      %Group{
        label: "Builds",
        icon: "package",
        items: [
          %Item{label: "Cargo workspace", slug: "/docs/examples/cargo-workspace"},
          %Item{label: "Go module", slug: "/docs/examples/go-module"},
          %Item{label: "Generated file", slug: "/docs/examples/generated-header"}
        ]
      },
      %Group{
        label: "Tests",
        icon: "circle_check",
        items: [
          %Item{label: "Preview affected tests", slug: "/docs/examples/affected-tests"},
          %Item{label: "Two languages", slug: "/docs/examples/test-suite"}
        ]
      },
      %Group{
        label: "Workflows",
        icon: "reload",
        items: [
          %Item{label: "Wait for a person", slug: "/docs/examples/wait-for-a-person"},
          %Item{label: "Branch trigger", slug: "/docs/examples/branch-trigger"}
        ]
      },
      %Group{
        label: "Sharing",
        icon: "users",
        items: [
          %Item{label: "Two checkouts", slug: "/docs/examples/shared-cache"}
        ]
      }
    ]
  end

  def tree_for_tab(:guides), do: guide_tree()

  def tree_for_tab(:providers) do
    [
      %Group{
        label: "Providers",
        icon: "server",
        items: [%Item{label: "Building a provider", slug: @provider_guide}]
      }
    ]
  end

  def item_active?(%Item{slug: slug}, current_slug) when is_binary(slug), do: slug == current_slug
  def item_active?(%Item{}, _current_slug), do: false

  def item_or_children_active?(%Item{slug: slug, items: items}, current_slug) do
    slug == current_slug or Enum.any?(items, &item_or_children_active?(&1, current_slug))
  end

  @doc """
  The navigation trail to a page: its group, any parent items, then the page,
  each as `%{label:, slug:}` with `slug` nil for entries without their own page.
  Empty when the page is not in the navigation.
  """
  def trail(slug) do
    slug
    |> tab_for_slug()
    |> tree_for_tab()
    |> Enum.find_value([], fn %Group{label: label, slug: group_slug, items: items} ->
      cond do
        group_slug == slug -> [%{label: label, slug: slug}]
        path = item_trail(items, slug) -> [%{label: label, slug: group_slug} | path]
        true -> nil
      end
    end)
  end

  defp item_trail(items, slug) do
    Enum.find_value(items, fn %Item{label: label, slug: item_slug, items: children} ->
      cond do
        item_slug == slug -> [%{label: label, slug: slug}]
        path = item_trail(children, slug) -> [%{label: label, slug: item_slug} | path]
        true -> nil
      end
    end)
  end

  @doc "A group's pages in reading order: its own page, when it has one, then its items'."
  def pages(%Group{slug: slug, label: label, items: items}) do
    page = if is_binary(slug), do: [%Item{label: label, slug: slug}], else: []
    page ++ flatten_pages(items)
  end

  defp flatten_pages(items) do
    Enum.flat_map(items, fn item ->
      page = if is_binary(item.slug), do: [item], else: []
      page ++ flatten_pages(item.items)
    end)
  end

  # Follows what Struo is: a language, the projects it reads, the commands that
  # validate a change, and where the work runs. Each group holds one kind of
  # thing: Infrastructure lists capabilities, Integrations the services that
  # provide them.
  def guide_tree do
    [
      %Group{
        label: "Users",
        icon: "book",
        slug: "/docs/guide",
        items: [
          %Item{label: "Why Struo", slug: "/docs/guide/why"},
          %Item{label: "Getting started", slug: "/docs/guide/getting-started"},
          %Item{label: "Key concepts", slug: "/docs/guide/concepts"},
          %Item{label: "Connect your agent", slug: "/docs/guide/harness"}
        ]
      },
      %Group{
        label: "The language",
        icon: "language",
        slug: "/docs/guide/language",
        items: [
          %Item{label: "Syntax", slug: "/docs/guide/syntax"},
          %Item{label: "Scripts", slug: "/docs/guide/scripted"},
          %Item{label: "Tools", slug: "/docs/guide/tools"},
          %Item{
            label: "Graph",
            slug: "/docs/guide/graph",
            items: [
              %Item{label: "Configurations", slug: "/docs/guide/graph/configuration"}
            ]
          },
          %Item{
            label: "Loops",
            slug: "/docs/guide/loops",
            items: [
              %Item{label: "Agents in loops", slug: "/docs/guide/loops/agents"},
              %Item{label: "Loop runs", slug: "/docs/guide/loops/runs"}
            ]
          },
          %Item{
            label: "Triggers",
            slug: "/docs/guide/infrastructure/triggers",
            status: :experimental,
            status_note:
              "The trigger format and worker interface are still being built and may " <>
                "change between releases. No CI service reads triggers natively yet.",
            items: [
              %Item{label: "Triggers in CI", slug: "/docs/guide/infrastructure/triggers/ci"}
            ]
          },
          %Item{
            label: "Secrets",
            slug: "/docs/guide/security/secrets",
            items: [
              %Item{label: "Secret sources", slug: "/docs/guide/security/secret-sources"}
            ]
          }
        ]
      },
      %Group{
        label: "Project types",
        icon: "list_tree",
        slug: "/docs/guide/graph/ecosystems",
        items: [
          %Item{
            label: "Android",
            slug: "/docs/guide/graph/android",
            icon: "android",
            status: :experimental
          },
          %Item{
            label: "Apple",
            slug: "/docs/guide/graph/apple",
            icon: "apple",
            items: [
              %Item{label: "Xcode projects", slug: "/docs/guide/graph/apple/xcode"},
              %Item{
                label: "iOS builds on Linux",
                slug: "/docs/guide/graph/apple/linux"
              },
              %Item{
                label: "Swift packages",
                slug: "/docs/guide/graph/swift-packages"
              }
            ]
          },
          %Item{
            label: "Bazel",
            slug: "/docs/guide/graph/bazel",
            icon: "bazel",
            status: :experimental
          },
          %Item{
            label: "Blood",
            slug: "/docs/guide/graph/blood",
            icon: "blood",
            status: :experimental
          },
          %Item{
            label: "C and C++",
            slug: "/docs/guide/graph/c",
            icon: "cplusplus"
          },
          %Item{
            label: "CMake",
            slug: "/docs/guide/graph/cmake",
            icon: "cplusplus"
          },
          %Item{
            label: "Container images",
            slug: "/docs/guide/graph/containers",
            icon: "containers"
          },
          %Item{
            label: "Dart",
            slug: "/docs/guide/graph/dart",
            icon: "dart",
            status: :experimental
          },
          %Item{
            label: "Elixir",
            slug: "/docs/guide/graph/elixir",
            icon: "elixir"
          },
          %Item{label: "Go", slug: "/docs/guide/graph/go", icon: "go"},
          %Item{
            label: "JavaScript",
            slug: "/docs/guide/graph/javascript",
            icon: "javascript"
          },
          %Item{
            label: "Kotlin",
            slug: "/docs/guide/graph/kotlin",
            icon: "kotlin"
          },
          %Item{label: "Nx", slug: "/docs/guide/graph/nx", icon: "nx"},
          %Item{
            label: "React Native",
            slug: "/docs/guide/graph/react-native",
            icon: "react-native",
            status: :experimental
          },
          %Item{
            label: "Rust",
            slug: "/docs/guide/graph/rust",
            icon: "rust",
            items: [
              %Item{label: "Build scripts", slug: "/docs/guide/graph/rust/build-scripts"},
              %Item{label: "Declared targets", slug: "/docs/guide/graph/rust/targets"},
              %Item{
                label: "Incremental compilation",
                slug: "/docs/guide/graph/rust/incremental"
              }
            ]
          },
          %Item{
            label: "Turborepo",
            slug: "/docs/guide/graph/turborepo",
            icon: "turborepo"
          },
          %Item{
            label: "Zig",
            slug: "/docs/guide/graph/zig",
            icon: "zig",
            status: :experimental
          }
        ]
      },
      %Group{
        label: "Validating a change",
        icon: "circle_check",
        items: [
          %Item{
            label: "Incremental builds",
            slug: "/docs/guide/local-execution/incremental-builds"
          },
          %Item{label: "Testing", slug: "/docs/guide/graph/testing"},
          %Item{label: "Test selection", slug: "/docs/guide/graph/test-selection"},
          %Item{label: "Test sharding", slug: "/docs/guide/graph/test-sharding"},
          %Item{label: "Linting", slug: "/docs/guide/graph/linting"},
          %Item{label: "What ran", slug: "/docs/guide/memory/evidence"},
          %Item{label: "CI", slug: "/docs/guide/ci"}
        ]
      },
      %Group{
        label: "Your computer",
        icon: "device_desktop",
        items: [
          %Item{label: "Local cache", slug: "/docs/guide/local-execution/local-cache"},
          %Item{label: "Memory limits", slug: "/docs/guide/local-execution/memory-limits"}
        ]
      },
      %Group{
        label: "Infrastructure",
        icon: "server",
        items: [
          %Item{label: "Remote cache", slug: "/docs/guide/infrastructure"},
          %Item{label: "Remote execution", slug: "/docs/guide/infrastructure/remote-execution"},
          %Item{label: "Artifacts", slug: "/docs/guide/infrastructure/artifacts"}
        ]
      },
      %Group{
        label: "Integrations",
        icon: "cloud_computing",
        items: [
          %Item{label: "Tuist", slug: "/docs/guide/infrastructure/tuist", icon: "tuist"},
          %Item{
            label: "Bazel Remote APIs",
            slug: "/docs/guide/infrastructure/reapi",
            icon: "server"
          },
          %Item{
            label: "HTTP cache",
            slug: "/docs/guide/infrastructure/http-cache",
            icon: "server"
          },
          %Item{
            label: "Object storage",
            slug: "/docs/guide/infrastructure/object-storage",
            icon: "database"
          }
        ]
      },
      %Group{
        label: "SDKs",
        icon: "package",
        slug: "/docs/guide/sdk",
        items: [
          %Item{label: "Rust", slug: "/docs/guide/sdk/rust", icon: "rust"},
          %Item{label: "Elixir", slug: "/docs/guide/sdk/elixir", icon: "elixir"},
          %Item{label: "Swift", slug: "/docs/guide/sdk/swift", icon: "swift"},
          %Item{label: "Ruby", slug: "/docs/guide/sdk/ruby", icon: "ruby"},
          %Item{
            label: "JavaScript",
            slug: "/docs/guide/sdk/javascript",
            icon: "javascript",
            items: [
              %Item{label: "In the browser", slug: "/docs/guide/sdk/javascript/browser"}
            ]
          },
          %Item{label: "C", slug: "/docs/guide/sdk/c", icon: "c"}
        ]
      }
    ]
  end

  def provider_contracts do
    %Group{
      label: "Provider contracts",
      icon: "server",
      items: [
        %Item{
          label: "Remote cache contract",
          slug: "/docs/reference/infrastructure/cache",
          items: [
            %Item{
              label: "HTTP cache protocol",
              slug: "/docs/reference/infrastructure/cache/http"
            },
            %Item{
              label: "Object storage layout",
              slug: "/docs/reference/infrastructure/cache/object-storage"
            },
            %Item{
              label: "Remote Execution API cache",
              slug: "/docs/reference/infrastructure/cache/reapi"
            }
          ]
        },
        %Item{
          label: "Remote execution contract",
          slug: "/docs/reference/infrastructure/execution"
        },
        %Item{
          label: "Artifacts contract",
          slug: "/docs/reference/infrastructure/artifacts"
        },
        %Item{label: "Live runs contract", slug: "/docs/reference/events"}
      ]
    }
  end

  def reference_tree do
    [
      %Group{
        label: "Reference",
        icon: "books",
        slug: "/docs/reference",
        items: [
          %Item{label: "Manifest", slug: "/docs/reference/manifest"},
          %Item{label: "Cache operations", slug: "/docs/reference/cache-cli"},
          %Item{label: "Progress file", slug: "/docs/reference/progress"},
          %Item{label: "SDKs", slug: "/docs/reference/sdk"}
        ]
      },
      %Group{
        label: "Modules",
        icon: "box_model_2",
        slug: "/docs/reference/modules",
        items: [
          %Item{label: "Target kind schema", slug: "/docs/reference/modules/schema"},
          %Item{label: "Implementation context", slug: "/docs/reference/modules/context"},
          %Item{label: "Actions", slug: "/docs/reference/modules/actions"},
          %Item{
            label: "File and download actions",
            slug: "/docs/reference/modules/file-actions"
          },
          %Item{label: "Providers", slug: "/docs/reference/modules/providers"},
          %Item{label: "Host functions", slug: "/docs/reference/modules/host-functions"},
          %Item{label: "Test kinds", slug: "/docs/reference/modules/tests"},
          %Item{label: "Lint kinds", slug: "/docs/reference/modules/linting"},
          %Item{label: "Loop helpers", slug: "/docs/reference/modules/loops"},
          %Item{label: "Secrets in modules", slug: "/docs/reference/modules/secrets"},
          %Item{label: "Resolvers", slug: "/docs/reference/modules/resolvers"},
          %Item{label: "Native projects", slug: "/docs/reference/modules/native-projects"},
          %Item{label: "Deferred planning", slug: "/docs/reference/modules/deferred"},
          %Item{label: "Local execution state", slug: "/docs/reference/modules/local-state"},
          %Item{label: "Toolchains", slug: "/docs/reference/modules/toolchains"},
          %Item{label: "Starlark evaluation", slug: "/docs/reference/modules/evaluation"},
          %Item{label: "Built-in helpers", slug: "/docs/reference/modules/helpers"}
        ]
      },
      provider_contracts(),
      %Group{
        label: "Model Context Protocol",
        icon: "webhook",
        slug: "/docs/reference/mcp",
        items: [%Item{label: "Tools", slug: "/docs/reference/mcp/tools"}]
      },
      %Group{
        label: "Commands",
        icon: "devices_code",
        slug: "/docs/reference/cli",
        items: commands("/docs/reference/cli")
      },
      %Group{
        label: "Target kinds",
        icon: "stack_2",
        slug: "/docs/reference/prelude",
        items: [
          target_group(
            "Core",
            ~w(alias archive_download archive_extract artifact filegroup genrule loop script script_environment script_file test_suite)
          ),
          target_group("Android", ~w(android_resource android_library android_local_test
                android_instrumentation_test android_binary)),
          target_group(
            "Apple",
            ~w(apple_library apple_system_module swift_macro apple_framework apple_application
                apple_executable apple_resource_bundle apple_thinned_package apple_test_bundle
                apple_xcframework_import apple_artifact_bundle_import swift_package_workspace
                swift_package_dependencies swift_package_pin swift_package_plugin
                swift_package_build_tools swift_package_catalog swift_package_lock_update
                swift_package_metadata)
          ),
          target_group(
            "Bazel",
            ~w(bazel_workspace bazel_target bazel_test bazel_binary
                bazel_module_metadata bazel_module_resolution bazel_repository_content bazel_resolved_graph)
          ),
          target_group("Blood", ~w(blood_workspace blood_binary blood_package blood_test
                blood_toolchain blood_packages)),
          target_group("C and C++", ~w(c_library)),
          target_group(
            "CMake",
            ~w(cmake_native_workspace cmake_workspace cmake_project cmake_target cmake_test)
          ),
          target_group("Containers", ~w(dockerfile_image oci_layer oci_image oci_index
                oci_pull oci_import oci_load oci_push)),
          target_group("Cross-platform", ~w(swift_android_library kotlin_apple_framework)),
          target_group(
            "Dart",
            ~w(pub_workspace pub_dependencies dart_package dart_binary dart_test)
          ),
          target_group("Elixir", ~w(mix_workspace mix_dependencies mix_package mix_project
                mix_release elixir_library elixir_test mix_hex_metadata mix_hex_source
                mix_repository_metadata mix_resolved_dependencies mix_source_metadata)),
          target_group(
            "GitHub Actions",
            ~w(github_workflows github_workflow github_job github_job_instance github_step
               github_action github_action_revision)
          ),
          target_group(
            "Go",
            ~w(go_workspace go_dependencies go_module go_module_resolution go_module_metadata
               go_resolved_graph go_package_probe go_package_dependencies go_source go_library
               go_binary go_test)
          ),
          target_group(
            "JavaScript",
            ~w(javascript_dependencies javascript_build javascript_berry_package
                javascript_lockfile javascript_node_modules javascript_package
                javascript_package_build javascript_registry_metadata
                javascript_runtime_metadata vitest_test jest_test node_test)
          ),
          target_group(
            "Kotlin",
            ~w(kotlin_jvm_library kotlin_jvm_binary kotlin_jvm_test java_import
               gradle_workspace gradle_java_compile gradle_dependencies maven_artifact gradle_classpath gradle_metadata_response gradle_lock_update gradle_declarations)
          ),
          target_group("LLVM", ~w(llvm_binary)),
          target_group("Nx", ~w(nx_workspace nx_task nx_test)),
          target_group("pnpm", ~w(pnpm_workspace pnpm_build pnpm_test)),
          target_group("Python", ~w(python_dependencies pytest_test)),
          target_group(
            "React Native",
            ~w(react_native_workspace react_native_dependencies react_native_module
                react_native_bundle react_native_codegen react_native_autolinking
                react_native_apple_application react_native_android_application react_native_metro)
          ),
          target_group("Ruby", ~w(rspec_test minitest_test)),
          target_group(
            "Rust",
            ~w(cargo_workspace cargo_dependencies cargo_dependency_set rust_library rust_mobile_library
                rust_binary rust_test rust_crate rust_proc_macro rust_build_script cargo_compile_unit
                cargo_graph_definitions cargo_lock_output cargo_lockfile cargo_registry_metadata cargo_source
                cargo_source_set lock_proposal)
          ),
          target_group("Shell", ~w(shellspec_test)),
          target_group(
            "System dependencies",
            ~w(github_release http_release github_release_metadata release_file system_dependency
                nix_closure nix_store_derivation)
          ),
          target_group("Turborepo", ~w(turbo_workspace turbo_task turbo_test)),
          target_group("Xcode", ~w(xcode_workspace xcode_package_catalog)),
          target_group(
            "Zig",
            ~w(zig_dependencies zig_dependency_update zig_package_source zig_package_probe zig_manifest_proposal
                zig_package zig_library zig_generated_library zig_options
                zig_c_library zig_binary zig_static_library zig_shared_library zig_test zig_configure
                zig_configure_binary zig_configure_test)
          )
        ]
      }
    ]
  end

  defp commands("/docs/" <> path = slug) do
    root = Path.join(StruoSiteWeb.Docs.root(), path)

    for file <- Path.wildcard(Path.join(root, "*.md")), Path.basename(file) != "index.md" do
      name = Path.basename(file, ".md")
      child = slug <> "/" <> name

      %Item{
        label: name,
        slug: child,
        items: if(File.dir?(Path.rootname(file)), do: commands(child), else: [])
      }
    end
  end

  defp target_group(label, kinds) do
    %Item{
      label: label,
      items: Enum.map(kinds, &%Item{label: &1, slug: "/docs/reference/prelude/#{&1}"})
    }
  end
end
