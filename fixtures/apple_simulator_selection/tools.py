import os
import sys
from pathlib import Path


args = sys.argv[1:]
program = Path(sys.argv[0])
workspace = program.parents[2]
platform = workspace / "Platforms/iPhoneSimulator.platform"


def record_simctl(*command):
    with (workspace / "simctl.log").open("a") as log:
        print(*command, file=log)


def xcrun(args):
    if args[:2] == ["--sdk", "iphonesimulator"]:
        args = args[2:]
    if args[0] == "--find" and args[1] in ("swiftc", "codesign", "ld"):
        print(program.with_name(args[1]))
    elif args == ["--show-sdk-version"]:
        print("17.5")
    elif args == ["--show-sdk-path"]:
        print(platform / "Developer/SDKs/iPhoneSimulator.sdk")
    elif args == ["--show-sdk-platform-path"]:
        print(platform)
    elif args == ["simctl", "list", "runtimes", "available"]:
        record_simctl(*args[1:])
        print("iOS 17.5 (17.5 - 21F79) - com.apple.CoreSimulator.SimRuntime.iOS-17-5")
    elif args == ["simctl", "list", "devices", "available"]:
        record_simctl(*args[1:])
        print("    iPhone 15 (CCCCCCCC-CCCC-CCCC-CCCC-CCCCCCCCCCCC) (Booted)")
        print("    Struo iPhone 15 (iOS 17.5) (AAAAAAAA-AAAA-AAAA-AAAA-AAAAAAAAAAAA) (Shutdown)")
    elif args[:2] == ["simctl", "spawn"]:
        record_simctl(*args[1:3])
    elif args[:2] not in (["simctl", "boot"], ["simctl", "bootstatus"]):
        sys.exit(f"unexpected xcrun invocation: {args}")


if program.name == "sh":
    # /bin/sh supplies a default when PATH is absent. Use a non-directory
    # instead, so actions must supply their own PATH for system tools.
    os.environ.setdefault("PATH", "/dev/null")
    os.execv("/bin/sh", ["/bin/sh", *args])
elif program.name == "xcrun":
    xcrun(args)
elif program.name == "swiftc":
    if args == ["--version"]:
        print("Apple Swift version test")
    else:
        output = Path(args[args.index("-o") + 1])
        output.parent.mkdir(parents=True, exist_ok=True)
        output.touch()
elif program.name == "codesign":
    output = Path(args[-1]) / "_CodeSignature/CodeResources"
    output.parent.mkdir(parents=True, exist_ok=True)
    output.touch()
