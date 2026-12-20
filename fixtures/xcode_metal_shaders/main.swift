import Metal

print(MTLCreateSystemDefaultDevice()?.makeDefaultLibrary()?.functionNames ?? [])
