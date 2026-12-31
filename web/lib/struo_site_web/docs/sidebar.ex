defmodule StruoSiteWeb.Docs.Sidebar do
  @moduledoc """
  Documentation navigation trees, top navigation, and footer.

  Two trees are selected by URL prefix (`tab_for_slug/1`): the reference tree
  under `/docs/reference` and the guide tree everywhere else. Slugs are the full
  `/docs/...` paths, so no path rewriting is needed at render time.

  A group may have its own page, the introduction to its section. The sidebar
  links the group's label to it instead of listing it as an item.
  """

  defmodule Item do
    @moduledoc false
    defstruct [:label, :slug, :url, :icon, :status, :status_note, items: []]
  end

  defmodule Group do
    @moduledoc false
    defstruct [:label, :slug, items: []]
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

  @doc "Top navigation shown in the docs header."
  def nav do
    [
      %{text: "Explore", href: "/docs", external: false},
      %{text: "Reference", href: "/docs/reference", external: false},
      %{text: "Releases", href: "https://github.com/tuist/struo/releases", external: true},
      %{text: "GitHub", href: "https://github.com/tuist/struo", external: true}
    ]
  end

  @doc "Footer text."
  def footer do
    %{message: "Released under an open-source license.", copyright: "Copyright © Tuist GmbH"}
  end

  @doc "Which tab (and therefore tree) a slug belongs to."
  def tab_for_slug(slug) when slug in ["/docs/guide/getting-started", "/docs/guide/concepts"],
    do: :reference

  def tab_for_slug("/docs/reference"), do: :reference
  def tab_for_slug("/docs/reference/" <> _), do: :reference
  def tab_for_slug(_), do: :guides

  def tree_for_tab(:reference), do: reference_tree()
  def tree_for_tab(_), do: guide_tree()

  def item_active?(%Item{slug: slug}, current_slug) when is_binary(slug), do: slug == current_slug
  def item_active?(%Item{}, _current_slug), do: false

  def item_or_children_active?(%Item{slug: slug, items: items}, current_slug) do
    slug == current_slug or Enum.any?(items, &item_or_children_active?(&1, current_slug))
  end

  @doc "Adjacent pages in reading order, excluding navigation-only groups."
  def adjacent_pages(slug) do
    pages =
      slug
      |> tab_for_slug()
      |> tree_for_tab()
      |> Enum.flat_map(&pages/1)

    case Enum.find_index(pages, &(&1.slug == slug)) do
      nil ->
        %{previous: nil, next: nil}

      index ->
        %{
          previous: if(index > 0, do: Enum.at(pages, index - 1)),
          next: Enum.at(pages, index + 1)
        }
    end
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

  def guide_tree do
    [
      %Group{
        label: "Your project",
        slug: "/docs/guide",
        items: [
          %Item{label: "Connect your agent", slug: "/docs/guide/harness"},
          %Item{label: "Why Struo", slug: "/docs/guide/why"},
          %Item{label: "Bazel alternatives", slug: "/docs/guide/bazel-alternatives"}
        ]
      },
      %Group{
        label: "Build performance",
        items: [
          %Item{
            label: "Incremental builds",
            slug: "/docs/guide/local-execution/incremental-builds"
          },
          %Item{label: "Local build cache", slug: "/docs/guide/local-execution/local-cache"},
          %Item{label: "CI build cache", slug: "/docs/guide/ci"},
          %Item{label: "Explain a cache miss", slug: "/docs/guide/memory/evidence"},
          %Item{label: "Remote execution", slug: "/docs/guide/infrastructure/remote-execution"},
          %Item{label: "Limit memory use", slug: "/docs/guide/local-execution/memory-limits"}
        ]
      },
      %Group{
        label: "Tests and checks",
        items: [
          %Item{label: "Run affected tests", slug: "/docs/guide/graph/test-selection"},
          %Item{label: "Split tests across jobs", slug: "/docs/guide/graph/test-sharding"},
          %Item{label: "Run tests", slug: "/docs/guide/graph/testing"},
          %Item{label: "Reuse lint checks", slug: "/docs/guide/graph/linting"}
        ]
      },
      %Group{
        label: "Reuse script results",
        slug: "/docs/guide/scripted",
        items: [
          %Item{label: "Track inputs and outputs", slug: "/docs/guide/scripted/caching"},
          %Item{label: "Declare tools", slug: "/docs/guide/scripted/dependencies"},
          %Item{label: "Connect scripts", slug: "/docs/guide/scripted/connecting"},
          %Item{label: "Check for missing inputs", slug: "/docs/guide/scripted/verification"}
        ]
      },
      %Group{
        label: "Use your existing build",
        items: [
          %Item{
            label: "Project types",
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
                  %Item{label: "Xcode Projects", slug: "/docs/guide/graph/apple/xcode"},
                  %Item{
                    label: "Build on Linux",
                    slug: "/docs/guide/graph/apple/linux"
                  },
                  %Item{
                    label: "Swift Packages",
                    slug: "/docs/guide/graph/swift-packages"
                  }
                ]
              },
              %Item{
                label: "Bazel",
                slug: "/docs/guide/graph/bazel",
                icon: "bazel"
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
                label: "Container Images",
                slug: "/docs/guide/graph/containers",
                icon: "containers"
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
              %Item{label: "Rust", slug: "/docs/guide/graph/rust", icon: "rust"},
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
          %Item{
            label: "Build definitions",
            slug: "/docs/guide/language",
            items: [
              %Item{
                label: "Syntax",
                slug: "/docs/guide/syntax",
                items: [%Item{label: "Starlark", slug: "/docs/guide/graph/starlark"}]
              },
              %Item{
                label: "Graph",
                slug: "/docs/guide/graph",
                items: [
                  %Item{label: "Configurations", slug: "/docs/guide/graph/configuration"},
                  %Item{
                    label: "System Dependencies",
                    slug: "/docs/guide/graph/system-dependencies"
                  }
                ]
              }
            ]
          }
        ]
      },
      %Group{
        label: "Automate workflows",
        items: [
          %Item{label: "Loops", slug: "/docs/guide/loops"},
          %Item{
            label: "Triggers",
            slug: "/docs/guide/infrastructure/triggers",
            status: :experimental,
            status_note:
              "The trigger format and worker interface are still being built and may " <>
                "change between releases. No CI service reads triggers natively yet.",
            items: [
              %Item{
                label: "GitHub Actions",
                slug: "/docs/guide/infrastructure/github-actions",
                icon: "github"
              },
              %Item{
                label: "Buildkite",
                slug: "/docs/guide/infrastructure/buildkite",
                icon: "buildkite"
              }
            ]
          }
        ]
      },
      %Group{
        label: "Infrastructure",
        slug: "/docs/guide/infrastructure",
        items: [
          %Item{label: "Artifacts", slug: "/docs/guide/infrastructure/artifacts"},
          %Item{label: "Bazel Remote APIs", slug: "/docs/guide/infrastructure/reapi"}
        ]
      },
      %Group{
        label: "Infrastructure Providers",
        items: [
          %Item{label: "Tuist", slug: "/docs/guide/infrastructure/tuist", icon: "tuist"},
          %Item{
            label: "HTTP Cache",
            slug: "/docs/guide/infrastructure/http-cache",
            icon: "server"
          },
          %Item{
            label: "Object Storage",
            slug: "/docs/guide/infrastructure/object-storage",
            icon: "database"
          }
        ]
      },
      %Group{
        label: "Follow a build",
        items: [
          %Item{
            label: "Terminal Integration",
            slug: "/docs/guide/local-execution/terminal-controls"
          },
          %Item{label: "The Sound of Your Build", slug: "/docs/guide/local-execution/sound"}
        ]
      },
      %Group{
        label: "Security",
        slug: "/docs/guide/security",
        items: [
          %Item{label: "Secrets", slug: "/docs/guide/security/secrets"},
          %Item{label: "Secret Sources", slug: "/docs/guide/security/secret-sources"},
          %Item{label: "Access Records", slug: "/docs/guide/security/access-records"}
        ]
      },
      %Group{
        label: "Coding Agents",
        items: [
          %Item{label: "What Agents Can Do", slug: "/docs/guide/agent-playbook"},
          %Item{
            label: "Memory",
            slug: "/docs/guide/memory",
            items: [
              %Item{label: "Reviews", slug: "/docs/guide/memory/reviews"}
            ]
          }
        ]
      },
      %Group{
        label: "SDKs",
        slug: "/docs/guide/sdk",
        items: [
          %Item{label: "Rust", slug: "/docs/guide/sdk/rust", icon: "rust"},
          %Item{label: "Elixir", slug: "/docs/guide/sdk/elixir", icon: "elixir"},
          %Item{label: "Swift", slug: "/docs/guide/sdk/swift", icon: "swift"},
          %Item{label: "Ruby", slug: "/docs/guide/sdk/ruby", icon: "ruby"},
          %Item{label: "JavaScript", slug: "/docs/guide/sdk/javascript", icon: "javascript"},
          %Item{label: "C", slug: "/docs/guide/sdk/c", icon: "c"}
        ]
      }
    ]
  end

  def reference_tree do
    [
      %Group{
        label: "Reference",
        slug: "/docs/reference",
        items: [
          %Item{label: "Getting Started", slug: "/docs/guide/getting-started"},
          %Item{label: "Key Concepts", slug: "/docs/guide/concepts"},
          %Item{label: "Manifest", slug: "/docs/reference/manifest"},
          %Item{
            label: "Infrastructure Providers",
            slug: "/docs/reference/infrastructure",
            items: [
              %Item{label: "Cache Contract", slug: "/docs/reference/infrastructure/cache"},
              %Item{
                label: "Execution Contract",
                slug: "/docs/reference/infrastructure/execution"
              },
              %Item{
                label: "Artifact Service Contract",
                slug: "/docs/reference/infrastructure/artifacts"
              },
              %Item{
                label: "Become a Provider",
                slug: "/docs/reference/infrastructure/providers"
              }
            ]
          },
          %Item{
            label: "Modules",
            slug: "/docs/reference/modules",
            items: [
              %Item{
                label: "Custom Lint Targets",
                slug: "/docs/reference/modules/linting"
              }
            ]
          },
          %Item{label: "Memory", slug: "/docs/reference/memory"},
          %Item{label: "Cache CLI", slug: "/docs/reference/cache-cli"},
          %Item{label: "Checks", slug: "/docs/reference/checks"},
          %Item{label: "Progress File", slug: "/docs/reference/progress"},
          %Item{label: "SDKs", slug: "/docs/reference/sdk"}
        ]
      },
      %Group{
        label: "Commands",
        slug: "/docs/reference/cli",
        items: [
          %Item{label: "artifact", slug: "/docs/reference/cli/artifact"},
          %Item{label: "auth", slug: "/docs/reference/cli/auth"},
          %Item{label: "build", slug: "/docs/reference/cli/build"},
          %Item{label: "cache", slug: "/docs/reference/cli/cache"},
          %Item{label: "connect", slug: "/docs/reference/cli/connect"},
          %Item{label: "edit", slug: "/docs/reference/cli/edit"},
          %Item{label: "evidence", slug: "/docs/reference/cli/evidence"},
          %Item{label: "exec", slug: "/docs/reference/cli/exec"},
          %Item{label: "lint", slug: "/docs/reference/cli/lint"},
          %Item{label: "lock", slug: "/docs/reference/cli/lock"},
          %Item{label: "loop", slug: "/docs/reference/cli/loop"},
          %Item{label: "mcp", slug: "/docs/reference/cli/mcp"},
          %Item{label: "query", slug: "/docs/reference/cli/query"},
          %Item{label: "run", slug: "/docs/reference/cli/run"},
          %Item{label: "runtime", slug: "/docs/reference/cli/runtime"},
          %Item{label: "test", slug: "/docs/reference/cli/test"},
          %Item{label: "toolchain", slug: "/docs/reference/cli/toolchain"}
        ]
      },
      %Group{
        label: "Target Kinds",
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
          target_group("Python", ~w(pytest_test)),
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
      },
      %Group{
        label: "Model Context Protocol",
        slug: "/docs/reference/mcp",
        items: [
          %Item{label: "Tools", slug: "/docs/reference/mcp/tools"}
        ]
      },
      %Group{
        label: "Live Run Event Protocol",
        slug: "/docs/reference/events"
      }
    ]
  end

  defp target_group(label, kinds) do
    %Item{
      label: label,
      items: Enum.map(kinds, &%Item{label: &1, slug: "/docs/reference/prelude/#{&1}"})
    }
  end
end
