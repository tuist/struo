import Shared

#if canImport(SupportKit)
@_cdecl("support_visible") public func supportVisible() {}
#else
@_cdecl("support_absent") public func supportAbsent() {}
#endif
