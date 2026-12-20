#include <metal_stdlib>
#include "ShaderNames.h"
using namespace metal;

[[ stitchable ]] half4 TINT_FUNCTION(float2 position, half4 color, half4 tintColor) { return tintColor; }
