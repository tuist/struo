#if os(watchOS)
public func watchValue() -> Int { 1 }
#else
public func phoneValue() -> Int { 2 }
#endif
