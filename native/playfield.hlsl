// Direct3D 11 HLSL counterpart to native/playfield.metal (Shader Model 5.0).

static const uint MATERIAL_SPRITE = 0;
static const uint MATERIAL_RUNWAY = 1;
static const uint MATERIAL_TAP_JUDGE = 2;
static const uint MATERIAL_HOLD_JUDGE = 3;

cbuffer ViewportParams : register(b0) {
    float2 viewport;
    float2 _viewportPad;
};

struct VertexInput {
    float2 position : POSITION;
    float2 uv       : TEXCOORD0;
    float4 color    : COLOR0;
    float  depth    : TEXCOORD1;
    float2 uvStep   : TEXCOORD2;
    float  blend    : TEXCOORD3;
    uint   material : BLENDINDICES0;
};

struct Varyings {
    float4 position : SV_Position;
    centroid float2 uv : TEXCOORD0;
    float4 color : COLOR0;
    nointerpolation float2 uvStep : TEXCOORD1;
    nointerpolation float blend : TEXCOORD2;
    nointerpolation uint material : BLENDINDICES0;
};

Varyings playfieldVertex(VertexInput item) {
    float2 pt = item.position / viewport;
    float w = item.depth;

    // CPU screen coordinates divide by max(w, near). Restore the homogeneous
    // position so D3D11 clips triangles crossing the camera, matching Metal.
    float2 plane = float2(2.0f * pt.x - 1.0f, 1.0f - 2.0f * pt.y) * max(w, 0.01f);

    Varyings outV;
    outV.position = float4(plane, w - 0.01f, w);
    outV.uv = item.uv;
    outV.color = item.color;
    outV.uvStep = item.uvStep;
    outV.blend = item.blend;
    outV.material = item.material;
    return outV;
}

Texture2D<float4> atlas : register(t0);
Texture2D<float4> track : register(t1);
SamplerState spriteSampler : register(s0);
SamplerState runwaySampler : register(s1);

float4 playfieldFragment(Varyings input) : SV_Target {
    // Compute UV derivatives unconditionally so anisotropic runway sampling
    // inside the material branch never triggers HLSL gradient-in-branch issues.
    float2 dx = ddx(input.uv);
    float2 dy = ddy(input.uv);

    if (input.material == MATERIAL_RUNWAY) {
        float3 runwayRgb = track.SampleGrad(runwaySampler, input.uv, dx, dy).rgb;
        return float4(runwayRgb, 1.0f) * input.color.a;
    }

    float4 pixel = atlas.SampleLevel(spriteSampler, input.uv, 0.0f);
    if (input.material == MATERIAL_TAP_JUDGE) {
        // Unlit/DstAlpha premultiplies RGB before Unity's SrcAlpha blend.
        pixel.rgb *= pixel.a * pixel.a;
        if (input.blend > 0.0f) {
            float4 next = atlas.SampleLevel(spriteSampler, input.uv + input.uvStep, 0.0f);
            next.rgb *= next.a * next.a;
            pixel = lerp(pixel, next, input.blend);
        }
        return pixel;
    }

    if (input.material == MATERIAL_HOLD_JUDGE) {
        // HoldJudge adds 0.5 to vertex alpha before its premultiplied SrcAlpha / One blend.
        float alpha = pixel.a * (input.color.a + 0.5f);
        return float4(pixel.rgb * input.color.rgb * alpha * saturate(alpha), 0.0f);
    }

    pixel *= input.color;
    pixel.rgb *= pixel.a;
    return pixel;
}

// Convert the resolved sRGB frame, after all alpha compositing, to Rec.709 RGB.
Texture2D<float4> transferSource : register(t0);
RWTexture2D<unorm float4> transferTarget : register(u0);

[numthreads(16, 8, 1)]
void encodeRec709(uint3 tid : SV_DispatchThreadID) {
    uint width, height;
    transferSource.GetDimensions(width, height);
    if (tid.x >= width || tid.y >= height) {
        return;
    }
    float3 rgb = transferSource.Load(int3(tid.xy, 0)).rgb;
    float3 linearRgb = (rgb <= 0.04045f)
        ? (rgb / 12.92f)
        : pow(max((rgb + 0.055f) / 1.055f, 0.0f), 2.4f);
    float3 encoded = (linearRgb < 0.018f)
        ? (4.5f * linearRgb)
        : (1.099f * pow(max(linearRgb, 0.0f), 0.45f) - 0.099f);
    transferTarget[tid.xy] = float4(encoded, 1.0f);
}

// Each thread packs an 8x2 pixel strip (four 2x2 chroma blocks) into 32-bit aligned
// stores in the video-range BT.709 I420 output buffer.
cbuffer PackParams : register(b0) {
    uint frameWidth;
    uint frameHeight;
    uint planeStride;
    uint _packPad;
};

Texture2D<float4> packSource : register(t0);
RWByteAddressBuffer planes : register(u0);

uint quantizeY(float3 rgb) {
    const float3 luma = float3(0.2126f, 0.7152f, 0.0722f);
    return uint(round(16.0f + 219.0f * dot(rgb, luma))) & 0xFFu;
}

[numthreads(8, 8, 1)]
void packI420(uint3 tid : SV_DispatchThreadID) {
    uint baseX = tid.x * 8u;
    uint baseY = tid.y * 2u;
    if (baseX >= frameWidth || baseY >= frameHeight) {
        return;
    }

    const float3 luma = float3(0.2126f, 0.7152f, 0.0722f);
    uint yRow0[2] = {0u, 0u};
    uint yRow1[2] = {0u, 0u};
    uint cbWord = 0u;
    uint crWord = 0u;

    [unroll]
    for (uint k = 0u; k < 4u; ++k) {
        uint ox = baseX + k * 2u;
        if (ox < frameWidth) {
            float3 p00 = packSource.Load(int3(ox,      baseY,      0)).rgb;
            float3 p01 = packSource.Load(int3(ox + 1u, baseY,      0)).rgb;
            float3 p10 = packSource.Load(int3(ox,      baseY + 1u, 0)).rgb;
            float3 p11 = packSource.Load(int3(ox + 1u, baseY + 1u, 0)).rgb;

            uint y00 = quantizeY(p00);
            uint y01 = quantizeY(p01);
            uint y10 = quantizeY(p10);
            uint y11 = quantizeY(p11);

            uint wordIdx = k >> 1u;
            uint shift = (k & 1u) * 16u;
            yRow0[wordIdx] |= (y00 | (y01 << 8u)) << shift;
            yRow1[wordIdx] |= (y10 | (y11 << 8u)) << shift;

            float3 avg = (p00 + p01 + p10 + p11) * 0.25f;
            float y = dot(avg, luma);
            uint cb = uint(round(128.0f + 112.0f * (avg.b - y) / (1.0f - luma.b))) & 0xFFu;
            uint cr = uint(round(128.0f + 112.0f * (avg.r - y) / (1.0f - luma.r))) & 0xFFu;
            cbWord |= cb << (k * 8u);
            crWord |= cr << (k * 8u);
        }
    }

    planes.Store2(baseY * planeStride + baseX, uint2(yRow0[0], yRow0[1]));
    planes.Store2((baseY + 1u) * planeStride + baseX, uint2(yRow1[0], yRow1[1]));

    uint lumaBytes = frameHeight * planeStride;
    uint chromaOffset = lumaBytes + tid.y * (planeStride / 2u) + tid.x * 4u;
    planes.Store(chromaOffset, cbWord);
    planes.Store(chromaOffset + lumaBytes / 4u, crWord);
}
