#if WATCH_APP
#if !os(watchOS) || targetEnvironment(simulator)
#error("Companion must build for a watchOS device")
#endif
#else
#if !os(iOS) || targetEnvironment(simulator)
#error("Phone must build for an iOS device")
#endif
#endif

print("Hello")
