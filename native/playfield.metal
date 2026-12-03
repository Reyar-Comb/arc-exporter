#include <metal_stdlib>
using namespace metal;

enum Material : uint { Sprite, Runway, TapJudge, HoldJudge };

struct Vertex {
    packed_float2 position;
    packed_float2 uv;
    uchar4 color;
    float depth;
    packed_float2 uvStep;
    float blend;
    uint material;
};
static_assert(sizeof(Vertex) == 40, "Rust/Metal vertex layout mismatch");

struct Varyings {
    float4 position [[position]];
    float2 uv [[centroid_perspective]];
    half4 color;
    float2 uvStep [[flat]];
    float blend [[flat]];
    uint material [[flat]];
};

vertex Varyings playfieldVertex(uint index [[vertex_id]],
                                const device Vertex *vertices [[buffer(0)]],
                                constant float2 &viewport [[buffer(1)]]) {
    const Vertex item = vertices[index];
    const float2 point = float2(item.position) / viewport;
    const float w = item.depth;

    // CPU screen coordinates divide by max(w, near). Restore the homogeneous
    // position so Metal clips triangles crossing the camera, including custom rotations.
    const float2 plane = float2(2 * point.x - 1, 1 - 2 * point.y) * max(w, 0.01f);
    return {float4(plane, w - 0.01f, w),
            float2(item.uv), half4(item.color) / 255.0h, float2(item.uvStep),
            item.blend, item.material};
}

fragment half4 playfieldFragment(Varyings input [[stage_in]],
                                 texture2d<half> atlas [[texture(0)]],
                                 texture2d<half> track [[texture(1)]]) {
    if (input.material == Runway) {
        constexpr sampler runway(s_address::clamp_to_edge, t_address::repeat,
                                 filter::linear, mip_filter::linear, max_anisotropy(4));
        return half4(track.sample(runway, input.uv).rgb, 1.0h) * input.color.a;
    }

    constexpr sampler sprite(filter::linear, address::clamp_to_edge);
    half4 pixel = atlas.sample(sprite, input.uv);
    if (input.material == TapJudge) {
        // Unlit/DstAlpha premultiplies RGB before Unity's SrcAlpha blend.
        pixel.rgb *= pixel.a * pixel.a;
        if (input.blend > 0) {
            half4 next = atlas.sample(sprite, input.uv + input.uvStep);
            next.rgb *= next.a * next.a;
            pixel = mix(pixel, next, half(input.blend));
        }
        return pixel;
    }

    if (input.material == HoldJudge) {
        // HoldJudge adds 0.5 to vertex alpha before its premultiplied SrcAlpha / One blend.
        half alpha = pixel.a * (input.color.a + 0.5h);
        return half4(pixel.rgb * input.color.rgb * alpha * saturate(alpha), 0.0h);
    }

    pixel *= input.color;
    pixel.rgb *= pixel.a;

    return pixel;
}

// Convert the resolved sRGB frame, after all alpha compositing, to Rec.709 RGB.
kernel void encodeRec709(texture2d<float, access::read> source [[texture(0)]],
                         texture2d<float, access::write> target [[texture(1)]],
                         uint2 p [[thread_position_in_grid]]) {
    if (p.x >= source.get_width() || p.y >= source.get_height()) {
        return;
    }
    const float3 rgb = source.read(p).rgb;
    const float3 linear = select(pow((rgb + 0.055f) / 1.055f, float3(2.4f)),
                                 rgb / 12.92f, rgb <= 0.04045f);
    const float3 encoded = select(1.099f * pow(linear, float3(0.45f)) - 0.099f,
                                  4.5f * linear, linear < 0.018f);
    target.write(float4(encoded, 1), p);
}

// Each invocation writes one 2×2 luma block and its shared Cb/Cr sample.
// libx264 and libx265 both accept these video-range BT.709 I420 planes.
kernel void packI420(texture2d<float, access::read> image [[texture(0)]],
                     device uchar *planes [[buffer(0)]],
                     constant uint &stride [[buffer(1)]],
                     uint2 block [[thread_position_in_grid]]) {
    const uint2 origin = block * 2;
    if (origin.x >= image.get_width() || origin.y >= image.get_height()) {
        return;
    }

    const float3 luma = float3(0.2126, 0.7152, 0.0722);
    float3 sum = 0.0;

    for (uint dy = 0; dy < 2; ++dy) {
        for (uint dx = 0; dx < 2; ++dx) {
            const uint2 p = origin + uint2(dx, dy);
            const float3 rgb = image.read(p).rgb;
            planes[p.y * stride + p.x] = uchar(round(16.0 + 219.0 * dot(rgb, luma)));
            sum += rgb;
        }
    }

    const float3 rgb = sum * 0.25;
    const float y = dot(rgb, luma);
    const uint lumaBytes = image.get_height() * stride;
    const uint chroma = lumaBytes + block.y * (stride / 2) + block.x;
    planes[chroma] = uchar(round(128.0 + 112.0 * (rgb.b - y) / (1.0 - luma.b)));
    planes[chroma + lumaBytes / 4] = uchar(round(128.0 + 112.0 * (rgb.r - y) / (1.0 - luma.r)));
}
