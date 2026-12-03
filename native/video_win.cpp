// Direct3D 11 offscreen renderer and 4-slot async I420 readback pipeline for Windows.
#define NOMINMAX
#define WIN32_LEAN_AND_MEAN
#include <d3d11.h>
#include <d3dcompiler.h>
#include <dxgi1_6.h>
#include <windows.h>
#include <wrl/client.h>

#include <algorithm>
#include <cstdint>
#include <cstdio>
#include <cstring>

using Microsoft::WRL::ComPtr;

extern "C" bool arc_export_cancelled(void);

typedef bool (*FrameConsumer)(void *context, const unsigned char *planes, int stride, int64_t pts);

struct Vertex {
    float xy[2];
    float uv[2];
    uint8_t color[4];
    float depth;
    float uvStep[2];
    float blend;
    uint32_t material;
};
static_assert(sizeof(Vertex) == 40, "Rust/D3D11 vertex layout mismatch");

struct TextureData {
    const unsigned char *pixels;
    int width;
    int height;
};

struct SceneAssets {
    TextureData atlas;
    TextureData track;
    const unsigned char *shader;
    size_t shaderLength;
};

struct alignas(16) ViewportConstants {
    float viewport[2];
    float pad[2];
};

struct alignas(16) PackConstants {
    uint32_t width;
    uint32_t height;
    uint32_t stride;
    uint32_t pad;
};

struct FrameSlot {
    ComPtr<ID3D11Buffer> stagingPlanes;
    int64_t index = 0;
};

struct Exporter {
    ComPtr<ID3D11Device> device;
    ComPtr<ID3D11DeviceContext> context;

    ComPtr<ID3D11VertexShader> vs;
    ComPtr<ID3D11PixelShader> ps;
    ComPtr<ID3D11InputLayout> inputLayout;
    ComPtr<ID3D11ComputeShader> csTransfer;
    ComPtr<ID3D11ComputeShader> csPack;

    ComPtr<ID3D11BlendState> blendState;
    ComPtr<ID3D11RasterizerState> rasterState;
    ComPtr<ID3D11SamplerState> spriteSampler;
    ComPtr<ID3D11SamplerState> runwaySampler;
    ComPtr<ID3D11Buffer> viewportCb;
    ComPtr<ID3D11Buffer> packCb;

    ComPtr<ID3D11ShaderResourceView> atlasSrv;
    ComPtr<ID3D11ShaderResourceView> trackSrv;

    ComPtr<ID3D11Texture2D> msaaTex;
    ComPtr<ID3D11RenderTargetView> msaaRtv;

    ComPtr<ID3D11Texture2D> srgbTex;
    ComPtr<ID3D11RenderTargetView> srgbRtv;
    ComPtr<ID3D11ShaderResourceView> srgbSrv;

    ComPtr<ID3D11Texture2D> colorTex;
    ComPtr<ID3D11RenderTargetView> colorRtv;
    ComPtr<ID3D11ShaderResourceView> colorSrv;
    ComPtr<ID3D11UnorderedAccessView> colorUav;

    ComPtr<ID3D11Buffer> vertexBuffer;
    size_t vertexCapacity = 0;

    ComPtr<ID3D11Buffer> gpuPlanes;
    ComPtr<ID3D11UnorderedAccessView> gpuPlanesUav;

    static constexpr int SLOT_COUNT = 4;
    FrameSlot slots[SLOT_COUNT];

    FrameConsumer consume = nullptr;
    bool rec709 = false;
    UINT samples = 1;
    int width = 0;
    int height = 0;
    int fps = 0;
    uint32_t planeStride = 0;
    int64_t submitted = 0;
    int64_t written = 0;
};

static bool fail(char *error, const char *message) {
    if (error) {
        std::snprintf(error, 1024, "%s", message ? message : "D3D11 failure");
    }
    return false;
}

static bool failHr(char *error, const char *prefix, HRESULT hr) {
    if (error) {
        std::snprintf(error, 1024, "%s (HRESULT 0x%08X)", prefix, static_cast<unsigned>(hr));
    }
    return false;
}

static ComPtr<IDXGIAdapter1> selectHighPerformanceAdapter() {
    ComPtr<IDXGIFactory1> factory1;
    if (FAILED(CreateDXGIFactory1(IID_PPV_ARGS(factory1.ReleaseAndGetAddressOf())))) {
        return nullptr;
    }
    ComPtr<IDXGIFactory6> factory6;
    if (SUCCEEDED(factory1.As(&factory6))) {
        for (UINT i = 0;; ++i) {
            ComPtr<IDXGIAdapter1> adapter;
            if (FAILED(factory6->EnumAdapterByGpuPreference(
                    i, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
                    IID_PPV_ARGS(adapter.ReleaseAndGetAddressOf())))) {
                break;
            }
            DXGI_ADAPTER_DESC1 desc = {};
            if (SUCCEEDED(adapter->GetDesc1(&desc)) &&
                (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE) == 0) {
                return adapter;
            }
        }
    }
    for (UINT i = 0;; ++i) {
        ComPtr<IDXGIAdapter1> adapter;
        if (FAILED(factory1->EnumAdapters1(i, adapter.ReleaseAndGetAddressOf()))) {
            break;
        }
        DXGI_ADAPTER_DESC1 desc = {};
        if (SUCCEEDED(adapter->GetDesc1(&desc)) && (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE) == 0) {
            return adapter;
        }
    }
    return nullptr;
}

static HRESULT createD3D11Device(ID3D11Device **outDevice, ID3D11DeviceContext **outContext) {
    ComPtr<IDXGIAdapter1> adapter = selectHighPerformanceAdapter();
    const D3D_FEATURE_LEVEL levels[] = {
        D3D_FEATURE_LEVEL_11_1,
        D3D_FEATURE_LEVEL_11_0,
    };
    D3D_FEATURE_LEVEL chosen = D3D_FEATURE_LEVEL_11_0;
    return D3D11CreateDevice(adapter.Get(),
                             adapter ? D3D_DRIVER_TYPE_UNKNOWN : D3D_DRIVER_TYPE_HARDWARE, nullptr,
                             D3D11_CREATE_DEVICE_BGRA_SUPPORT, levels, ARRAYSIZE(levels),
                             D3D11_SDK_VERSION, outDevice, &chosen, outContext);
}

static bool compileBlob(const void *src, size_t len, const char *entry, const char *target,
                        ID3DBlob **blob, char *error) {
    ComPtr<ID3DBlob> errors;
    HRESULT hr =
        D3DCompile(src, len, "playfield.hlsl", nullptr, nullptr, entry, target,
                   D3DCOMPILE_OPTIMIZATION_LEVEL3, 0, blob, errors.ReleaseAndGetAddressOf());
    if (FAILED(hr)) {
        if (errors && errors->GetBufferPointer()) {
            return fail(error, static_cast<const char *>(errors->GetBufferPointer()));
        }
        return failHr(error, "D3DCompile failed", hr);
    }
    return true;
}

static bool uploadTexture(Exporter *exp, const TextureData &src, bool mipmaps,
                          ID3D11ShaderResourceView **outSrv, char *error) {
    D3D11_TEXTURE2D_DESC desc = {};
    desc.Width = static_cast<UINT>(src.width);
    desc.Height = static_cast<UINT>(src.height);
    desc.MipLevels = mipmaps ? 0 : 1;
    desc.ArraySize = 1;
    desc.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
    desc.SampleDesc.Count = 1;
    desc.Usage = D3D11_USAGE_DEFAULT;
    desc.BindFlags = D3D11_BIND_SHADER_RESOURCE | (mipmaps ? D3D11_BIND_RENDER_TARGET : 0);
    desc.MiscFlags = mipmaps ? D3D11_RESOURCE_MISC_GENERATE_MIPS : 0;

    D3D11_SUBRESOURCE_DATA initData = {};
    initData.pSysMem = src.pixels;
    initData.SysMemPitch = static_cast<UINT>(src.width) * 4;

    ComPtr<ID3D11Texture2D> tex;
    HRESULT hr = exp->device->CreateTexture2D(&desc, mipmaps ? nullptr : &initData,
                                              tex.ReleaseAndGetAddressOf());
    if (FAILED(hr)) {
        return failHr(error, "Cannot create skin texture", hr);
    }

    D3D11_SHADER_RESOURCE_VIEW_DESC srvDesc = {};
    srvDesc.Format = desc.Format;
    srvDesc.ViewDimension = D3D11_SRV_DIMENSION_TEXTURE2D;
    srvDesc.Texture2D.MostDetailedMip = 0;
    srvDesc.Texture2D.MipLevels = static_cast<UINT>(-1);

    hr = exp->device->CreateShaderResourceView(tex.Get(), &srvDesc, outSrv);
    if (FAILED(hr)) {
        return failHr(error, "Cannot create texture SRV", hr);
    }

    if (mipmaps) {
        exp->context->UpdateSubresource(tex.Get(), 0, nullptr, src.pixels,
                                        static_cast<UINT>(src.width) * 4, 0);
        exp->context->GenerateMips(*outSrv);
    }
    return true;
}

static bool createColorTexture(Exporter *exp, bool allowUav, ID3D11Texture2D **outTex,
                               ID3D11RenderTargetView **outRtv, ID3D11ShaderResourceView **outSrv,
                               ID3D11UnorderedAccessView **outUav, char *error) {
    D3D11_TEXTURE2D_DESC desc = {};
    desc.Width = static_cast<UINT>(exp->width);
    desc.Height = static_cast<UINT>(exp->height);
    desc.MipLevels = 1;
    desc.ArraySize = 1;
    desc.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
    desc.SampleDesc.Count = 1;
    desc.Usage = D3D11_USAGE_DEFAULT;
    desc.BindFlags = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE |
                     (allowUav ? D3D11_BIND_UNORDERED_ACCESS : 0);

    HRESULT hr = exp->device->CreateTexture2D(&desc, nullptr, outTex);
    if (FAILED(hr)) {
        return failHr(error, "Cannot create color target texture", hr);
    }
    if (outRtv && FAILED(hr = exp->device->CreateRenderTargetView(*outTex, nullptr, outRtv))) {
        return failHr(error, "Cannot create color target RTV", hr);
    }
    if (outSrv && FAILED(hr = exp->device->CreateShaderResourceView(*outTex, nullptr, outSrv))) {
        return failHr(error, "Cannot create color target SRV", hr);
    }
    if (allowUav && outUav &&
        FAILED(hr = exp->device->CreateUnorderedAccessView(*outTex, nullptr, outUav))) {
        return failHr(error, "Cannot create color target UAV", hr);
    }
    return true;
}

static bool prepareRenderer(Exporter *exp, int width, int height, const SceneAssets *assets,
                            char *error) {
    exp->width = width;
    exp->height = height;

    HRESULT hr = createD3D11Device(exp->device.ReleaseAndGetAddressOf(),
                                   exp->context.ReleaseAndGetAddressOf());
    if (FAILED(hr)) {
        return failHr(error, "D3D11 device unavailable", hr);
    }

    if (!uploadTexture(exp, assets->atlas, false, exp->atlasSrv.ReleaseAndGetAddressOf(), error) ||
        !uploadTexture(exp, assets->track, true, exp->trackSrv.ReleaseAndGetAddressOf(), error)) {
        return false;
    }

    UINT qualityLevels = 0;
    if (SUCCEEDED(exp->device->CheckMultisampleQualityLevels(DXGI_FORMAT_R8G8B8A8_UNORM, 4,
                                                             &qualityLevels)) &&
        qualityLevels > 0) {
        exp->samples = 4;
    } else {
        exp->samples = 1;
    }

    ComPtr<ID3DBlob> vsBlob, psBlob;
    if (!compileBlob(assets->shader, assets->shaderLength, "playfieldVertex", "vs_5_0",
                     vsBlob.ReleaseAndGetAddressOf(), error) ||
        !compileBlob(assets->shader, assets->shaderLength, "playfieldFragment", "ps_5_0",
                     psBlob.ReleaseAndGetAddressOf(), error)) {
        return false;
    }
    if (FAILED(hr = exp->device->CreateVertexShader(vsBlob->GetBufferPointer(),
                                                    vsBlob->GetBufferSize(), nullptr,
                                                    exp->vs.ReleaseAndGetAddressOf())) ||
        FAILED(hr = exp->device->CreatePixelShader(psBlob->GetBufferPointer(),
                                                   psBlob->GetBufferSize(), nullptr,
                                                   exp->ps.ReleaseAndGetAddressOf()))) {
        return failHr(error, "Cannot create D3D11 render shaders", hr);
    }

    const D3D11_INPUT_ELEMENT_DESC layout[] = {
        {"POSITION", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 8, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"COLOR", 0, DXGI_FORMAT_R8G8B8A8_UNORM, 0, 16, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"TEXCOORD", 1, DXGI_FORMAT_R32_FLOAT, 0, 20, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"TEXCOORD", 2, DXGI_FORMAT_R32G32_FLOAT, 0, 24, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"TEXCOORD", 3, DXGI_FORMAT_R32_FLOAT, 0, 32, D3D11_INPUT_PER_VERTEX_DATA, 0},
        {"BLENDINDICES", 0, DXGI_FORMAT_R32_UINT, 0, 36, D3D11_INPUT_PER_VERTEX_DATA, 0},
    };
    if (FAILED(hr = exp->device->CreateInputLayout(
                   layout, ARRAYSIZE(layout), vsBlob->GetBufferPointer(), vsBlob->GetBufferSize(),
                   exp->inputLayout.ReleaseAndGetAddressOf()))) {
        return failHr(error, "Cannot create vertex input layout", hr);
    }

    if (exp->rec709) {
        ComPtr<ID3DBlob> csBlob;
        if (!compileBlob(assets->shader, assets->shaderLength, "encodeRec709", "cs_5_0",
                         csBlob.ReleaseAndGetAddressOf(), error)) {
            return false;
        }
        if (FAILED(hr = exp->device->CreateComputeShader(
                       csBlob->GetBufferPointer(), csBlob->GetBufferSize(), nullptr,
                       exp->csTransfer.ReleaseAndGetAddressOf()))) {
            return failHr(error, "Cannot create Rec.709 compute shader", hr);
        }
    }

    if (exp->consume) {
        ComPtr<ID3DBlob> csBlob;
        if (!compileBlob(assets->shader, assets->shaderLength, "packI420", "cs_5_0",
                         csBlob.ReleaseAndGetAddressOf(), error)) {
            return false;
        }
        if (FAILED(hr = exp->device->CreateComputeShader(csBlob->GetBufferPointer(),
                                                         csBlob->GetBufferSize(), nullptr,
                                                         exp->csPack.ReleaseAndGetAddressOf()))) {
            return failHr(error, "Cannot create I420 compute shader", hr);
        }
    }

    D3D11_BLEND_DESC blendDesc = {};
    blendDesc.RenderTarget[0].BlendEnable = TRUE;
    blendDesc.RenderTarget[0].SrcBlend = D3D11_BLEND_ONE;
    blendDesc.RenderTarget[0].DestBlend = D3D11_BLEND_INV_SRC_ALPHA;
    blendDesc.RenderTarget[0].BlendOp = D3D11_BLEND_OP_ADD;
    blendDesc.RenderTarget[0].SrcBlendAlpha = D3D11_BLEND_ONE;
    blendDesc.RenderTarget[0].DestBlendAlpha = D3D11_BLEND_INV_SRC_ALPHA;
    blendDesc.RenderTarget[0].BlendOpAlpha = D3D11_BLEND_OP_ADD;
    blendDesc.RenderTarget[0].RenderTargetWriteMask = D3D11_COLOR_WRITE_ENABLE_ALL;
    if (FAILED(hr = exp->device->CreateBlendState(&blendDesc,
                                                  exp->blendState.ReleaseAndGetAddressOf()))) {
        return failHr(error, "Cannot create blend state", hr);
    }

    D3D11_RASTERIZER_DESC rastDesc = {};
    rastDesc.FillMode = D3D11_FILL_SOLID;
    rastDesc.CullMode = D3D11_CULL_NONE;
    rastDesc.DepthClipEnable = TRUE;
    rastDesc.MultisampleEnable = (exp->samples > 1) ? TRUE : FALSE;
    if (FAILED(hr = exp->device->CreateRasterizerState(
                   &rastDesc, exp->rasterState.ReleaseAndGetAddressOf()))) {
        return failHr(error, "Cannot create rasterizer state", hr);
    }

    D3D11_SAMPLER_DESC spriteDesc = {};
    spriteDesc.Filter = D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT;
    spriteDesc.AddressU = D3D11_TEXTURE_ADDRESS_CLAMP;
    spriteDesc.AddressV = D3D11_TEXTURE_ADDRESS_CLAMP;
    spriteDesc.AddressW = D3D11_TEXTURE_ADDRESS_CLAMP;
    spriteDesc.MaxLOD = D3D11_FLOAT32_MAX;
    if (FAILED(hr = exp->device->CreateSamplerState(&spriteDesc,
                                                    exp->spriteSampler.ReleaseAndGetAddressOf()))) {
        return failHr(error, "Cannot create sprite sampler", hr);
    }

    D3D11_SAMPLER_DESC runwayDesc = {};
    runwayDesc.Filter = D3D11_FILTER_ANISOTROPIC;
    runwayDesc.AddressU = D3D11_TEXTURE_ADDRESS_CLAMP;
    runwayDesc.AddressV = D3D11_TEXTURE_ADDRESS_WRAP;
    runwayDesc.AddressW = D3D11_TEXTURE_ADDRESS_CLAMP;
    runwayDesc.MaxAnisotropy = 4;
    runwayDesc.MinLOD = 0.0f;
    runwayDesc.MaxLOD = D3D11_FLOAT32_MAX;
    if (FAILED(hr = exp->device->CreateSamplerState(&runwayDesc,
                                                    exp->runwaySampler.ReleaseAndGetAddressOf()))) {
        return failHr(error, "Cannot create runway sampler", hr);
    }

    ViewportConstants vpConst = {{static_cast<float>(width) / height * 900.0f, 900.0f},
                                 {0.0f, 0.0f}};
    D3D11_BUFFER_DESC cbDesc = {};
    cbDesc.ByteWidth = sizeof(ViewportConstants);
    cbDesc.Usage = D3D11_USAGE_IMMUTABLE;
    cbDesc.BindFlags = D3D11_BIND_CONSTANT_BUFFER;
    D3D11_SUBRESOURCE_DATA vpInit = {&vpConst, 0, 0};
    if (FAILED(hr = exp->device->CreateBuffer(&cbDesc, &vpInit,
                                              exp->viewportCb.ReleaseAndGetAddressOf()))) {
        return failHr(error, "Cannot create viewport constant buffer", hr);
    }

    if (exp->samples > 1) {
        D3D11_TEXTURE2D_DESC msaaDesc = {};
        msaaDesc.Width = static_cast<UINT>(width);
        msaaDesc.Height = static_cast<UINT>(height);
        msaaDesc.MipLevels = 1;
        msaaDesc.ArraySize = 1;
        msaaDesc.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
        msaaDesc.SampleDesc.Count = exp->samples;
        msaaDesc.SampleDesc.Quality = 0;
        msaaDesc.Usage = D3D11_USAGE_DEFAULT;
        msaaDesc.BindFlags = D3D11_BIND_RENDER_TARGET;
        if (FAILED(hr = exp->device->CreateTexture2D(&msaaDesc, nullptr,
                                                     exp->msaaTex.ReleaseAndGetAddressOf())) ||
            FAILED(hr = exp->device->CreateRenderTargetView(
                       exp->msaaTex.Get(), nullptr, exp->msaaRtv.ReleaseAndGetAddressOf()))) {
            return failHr(error, "Cannot create MSAA render target", hr);
        }
    }

    if (!createColorTexture(
            exp, exp->rec709, exp->colorTex.ReleaseAndGetAddressOf(),
            exp->colorRtv.ReleaseAndGetAddressOf(), exp->colorSrv.ReleaseAndGetAddressOf(),
            exp->rec709 ? exp->colorUav.ReleaseAndGetAddressOf() : nullptr, error)) {
        return false;
    }
    if (exp->rec709 && !createColorTexture(exp, false, exp->srgbTex.ReleaseAndGetAddressOf(),
                                           exp->srgbRtv.ReleaseAndGetAddressOf(),
                                           exp->srgbSrv.ReleaseAndGetAddressOf(), nullptr, error)) {
        return false;
    }

    return true;
}

static bool uploadVertices(Exporter *exp, const void *vertices, size_t bytes, char *error) {
    if (bytes == 0) {
        return true;
    }
    if (!exp->vertexBuffer || exp->vertexCapacity < bytes) {
        exp->vertexBuffer.Reset();
        exp->vertexCapacity = std::max<size_t>(bytes * 2, 4096);
        D3D11_BUFFER_DESC vbDesc = {};
        vbDesc.ByteWidth = static_cast<UINT>(exp->vertexCapacity);
        vbDesc.Usage = D3D11_USAGE_DYNAMIC;
        vbDesc.BindFlags = D3D11_BIND_VERTEX_BUFFER;
        vbDesc.CPUAccessFlags = D3D11_CPU_ACCESS_WRITE;
        HRESULT hr =
            exp->device->CreateBuffer(&vbDesc, nullptr, exp->vertexBuffer.ReleaseAndGetAddressOf());
        if (FAILED(hr)) {
            return failHr(error, "Cannot allocate vertex buffer", hr);
        }
    }

    D3D11_MAPPED_SUBRESOURCE mapped = {};
    HRESULT hr = exp->context->Map(exp->vertexBuffer.Get(), 0, D3D11_MAP_WRITE_DISCARD, 0, &mapped);
    if (FAILED(hr)) {
        return failHr(error, "Cannot map vertex buffer", hr);
    }
    std::memcpy(mapped.pData, vertices, bytes);
    exp->context->Unmap(exp->vertexBuffer.Get(), 0);
    return true;
}

static void drawPlayfield(Exporter *exp, size_t count) {
    ID3D11Texture2D *resolveDst = exp->rec709 ? exp->srgbTex.Get() : exp->colorTex.Get();
    ID3D11RenderTargetView *directRtv = exp->rec709 ? exp->srgbRtv.Get() : exp->colorRtv.Get();
    ID3D11RenderTargetView *rtv = (exp->samples > 1) ? exp->msaaRtv.Get() : directRtv;

    const float clearColor[4] = {0.12f, 0.10f, 0.18f, 1.0f};
    exp->context->ClearRenderTargetView(rtv, clearColor);
    exp->context->OMSetRenderTargets(1, &rtv, nullptr);

    const float blendFactor[4] = {0.0f, 0.0f, 0.0f, 0.0f};
    exp->context->OMSetBlendState(exp->blendState.Get(), blendFactor, 0xFFFFFFFFu);
    exp->context->RSSetState(exp->rasterState.Get());

    D3D11_VIEWPORT vp = {};
    vp.Width = static_cast<float>(exp->width);
    vp.Height = static_cast<float>(exp->height);
    vp.MinDepth = 0.0f;
    vp.MaxDepth = 1.0f;
    exp->context->RSSetViewports(1, &vp);

    if (count > 0) {
        UINT stride = sizeof(Vertex);
        UINT offset = 0;
        ID3D11Buffer *vb = exp->vertexBuffer.Get();
        exp->context->IASetInputLayout(exp->inputLayout.Get());
        exp->context->IASetVertexBuffers(0, 1, &vb, &stride, &offset);
        exp->context->IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);

        ID3D11Buffer *cb = exp->viewportCb.Get();
        exp->context->VSSetShader(exp->vs.Get(), nullptr, 0);
        exp->context->VSSetConstantBuffers(0, 1, &cb);

        ID3D11ShaderResourceView *srvs[2] = {exp->atlasSrv.Get(), exp->trackSrv.Get()};
        ID3D11SamplerState *samplers[2] = {exp->spriteSampler.Get(), exp->runwaySampler.Get()};
        exp->context->PSSetShader(exp->ps.Get(), nullptr, 0);
        exp->context->PSSetShaderResources(0, 2, srvs);
        exp->context->PSSetSamplers(0, 2, samplers);

        exp->context->Draw(static_cast<UINT>(count), 0);
    }

    // Unbind render targets before resolved textures are bound as SRVs/UAVs in compute passes.
    ID3D11RenderTargetView *nullRtv = nullptr;
    exp->context->OMSetRenderTargets(1, &nullRtv, nullptr);

    if (exp->samples > 1) {
        exp->context->ResolveSubresource(resolveDst, 0, exp->msaaTex.Get(), 0,
                                         DXGI_FORMAT_R8G8B8A8_UNORM);
    }
}

static void dispatchTransferAndPack(Exporter *exp) {
    ID3D11ShaderResourceView *nullSrv = nullptr;
    ID3D11UnorderedAccessView *nullUav = nullptr;

    if (exp->rec709) {
        ID3D11ShaderResourceView *srv = exp->srgbSrv.Get();
        ID3D11UnorderedAccessView *uav = exp->colorUav.Get();
        exp->context->CSSetShader(exp->csTransfer.Get(), nullptr, 0);
        exp->context->CSSetShaderResources(0, 1, &srv);
        exp->context->CSSetUnorderedAccessViews(0, 1, &uav, nullptr);
        exp->context->Dispatch(static_cast<UINT>((exp->width + 15) / 16),
                               static_cast<UINT>((exp->height + 7) / 8), 1);
        exp->context->CSSetShaderResources(0, 1, &nullSrv);
        exp->context->CSSetUnorderedAccessViews(0, 1, &nullUav, nullptr);
    }

    if (exp->consume) {
        ID3D11ShaderResourceView *srv = exp->colorSrv.Get();
        ID3D11UnorderedAccessView *uav = exp->gpuPlanesUav.Get();
        ID3D11Buffer *cb = exp->packCb.Get();
        exp->context->CSSetShader(exp->csPack.Get(), nullptr, 0);
        exp->context->CSSetConstantBuffers(0, 1, &cb);
        exp->context->CSSetShaderResources(0, 1, &srv);
        exp->context->CSSetUnorderedAccessViews(0, 1, &uav, nullptr);
        exp->context->Dispatch(static_cast<UINT>((exp->width + 63) / 64),
                               static_cast<UINT>((exp->height + 15) / 16), 1);
        exp->context->CSSetShaderResources(0, 1, &nullSrv);
        exp->context->CSSetUnorderedAccessViews(0, 1, &nullUav, nullptr);
    }
}

static bool appendOldestFrame(Exporter *exp, void *context, char *error) {
    if (arc_export_cancelled()) {
        return fail(error, "Export cancelled");
    }
    FrameSlot &slot = exp->slots[exp->written % Exporter::SLOT_COUNT];
    D3D11_MAPPED_SUBRESOURCE mapped = {};
    HRESULT hr = exp->context->Map(slot.stagingPlanes.Get(), 0, D3D11_MAP_READ, 0, &mapped);
    if (FAILED(hr)) {
        return failHr(error, "Cannot map encoded frame planes", hr);
    }
    bool ok = exp->consume(context, static_cast<const unsigned char *>(mapped.pData),
                           static_cast<int>(exp->planeStride), slot.index);
    exp->context->Unmap(slot.stagingPlanes.Get(), 0);
    if (!ok) {
        return fail(error, "Encoder rejected frame");
    }
    exp->written++;
    return true;
}

extern "C" bool can_decode_av1() {
    // D3D11_DECODER_PROFILE_AV1_VLD_PROFILE0: {b8be4ccb-cf53-46ba-8d59-d6b8a6da5d2a}
    static const GUID kAv1Profile0 = {
        0xb8be4ccb, 0xcf53, 0x46ba, {0x8d, 0x59, 0xd6, 0xb8, 0xa6, 0xda, 0x5d, 0x2a}};

    ComPtr<ID3D11Device> device;
    ComPtr<ID3D11DeviceContext> context;
    if (FAILED(
            createD3D11Device(device.ReleaseAndGetAddressOf(), context.ReleaseAndGetAddressOf()))) {
        return false;
    }
    ComPtr<ID3D11VideoDevice> videoDevice;
    if (FAILED(device.As(&videoDevice))) {
        return false;
    }
    UINT count = videoDevice->GetVideoDecoderProfileCount();
    for (UINT i = 0; i < count; ++i) {
        GUID profile = {};
        if (SUCCEEDED(videoDevice->GetVideoDecoderProfile(i, &profile)) &&
            IsEqualGUID(profile, kAv1Profile0)) {
            return true;
        }
    }
    return false;
}

extern "C" void *video_open(const char * /*path*/, int width, int height, int fps, int /*bitrate*/,
                            bool rec709, const SceneAssets *assets, FrameConsumer consume,
                            char *error) {
    if (!consume) {
        fail(error, "Windows exporter requires an FFmpeg frame consumer");
        return nullptr;
    }

    auto *exp = new Exporter();
    exp->consume = consume;
    exp->rec709 = rec709;
    exp->fps = fps;
    exp->planeStride = static_cast<uint32_t>((width + 63) & ~63);

    if (!prepareRenderer(exp, width, height, assets, error)) {
        delete exp;
        return nullptr;
    }

    size_t ySize = static_cast<size_t>(exp->planeStride) * static_cast<size_t>(height);
    size_t totalBytes = ySize + ySize / 2;

    D3D11_BUFFER_DESC gpuDesc = {};
    gpuDesc.ByteWidth = static_cast<UINT>(totalBytes);
    gpuDesc.Usage = D3D11_USAGE_DEFAULT;
    gpuDesc.BindFlags = D3D11_BIND_UNORDERED_ACCESS;
    gpuDesc.MiscFlags = D3D11_RESOURCE_MISC_BUFFER_ALLOW_RAW_VIEWS;
    HRESULT hr =
        exp->device->CreateBuffer(&gpuDesc, nullptr, exp->gpuPlanes.ReleaseAndGetAddressOf());
    if (FAILED(hr)) {
        failHr(error, "Cannot create GPU I420 plane buffer", hr);
        delete exp;
        return nullptr;
    }

    D3D11_UNORDERED_ACCESS_VIEW_DESC uavDesc = {};
    uavDesc.Format = DXGI_FORMAT_R32_TYPELESS;
    uavDesc.ViewDimension = D3D11_UAV_DIMENSION_BUFFER;
    uavDesc.Buffer.FirstElement = 0;
    uavDesc.Buffer.NumElements = static_cast<UINT>(totalBytes / 4);
    uavDesc.Buffer.Flags = D3D11_BUFFER_UAV_FLAG_RAW;
    hr = exp->device->CreateUnorderedAccessView(exp->gpuPlanes.Get(), &uavDesc,
                                                exp->gpuPlanesUav.ReleaseAndGetAddressOf());
    if (FAILED(hr)) {
        failHr(error, "Cannot create GPU I420 UAV", hr);
        delete exp;
        return nullptr;
    }

    PackConstants packConst = {static_cast<uint32_t>(width), static_cast<uint32_t>(height),
                               exp->planeStride, 0};
    D3D11_BUFFER_DESC cbDesc = {};
    cbDesc.ByteWidth = sizeof(PackConstants);
    cbDesc.Usage = D3D11_USAGE_IMMUTABLE;
    cbDesc.BindFlags = D3D11_BIND_CONSTANT_BUFFER;
    D3D11_SUBRESOURCE_DATA cbInit = {&packConst, 0, 0};
    hr = exp->device->CreateBuffer(&cbDesc, &cbInit, exp->packCb.ReleaseAndGetAddressOf());
    if (FAILED(hr)) {
        failHr(error, "Cannot create pack constant buffer", hr);
        delete exp;
        return nullptr;
    }

    D3D11_BUFFER_DESC stageDesc = {};
    stageDesc.ByteWidth = static_cast<UINT>(totalBytes);
    stageDesc.Usage = D3D11_USAGE_STAGING;
    stageDesc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    for (int i = 0; i < Exporter::SLOT_COUNT; ++i) {
        hr = exp->device->CreateBuffer(&stageDesc, nullptr,
                                       exp->slots[i].stagingPlanes.ReleaseAndGetAddressOf());
        if (FAILED(hr)) {
            failHr(error, "Cannot create staging plane buffer", hr);
            delete exp;
            return nullptr;
        }
    }

    return exp;
}

extern "C" bool video_frame(void *handle, void *context, const void *vertices, size_t count,
                            size_t bytes, char *error) {
    auto *exp = static_cast<Exporter *>(handle);
    if (exp->submitted - exp->written == Exporter::SLOT_COUNT &&
        !appendOldestFrame(exp, context, error)) {
        return false;
    }

    if (!uploadVertices(exp, vertices, bytes, error)) {
        return false;
    }

    drawPlayfield(exp, count);
    dispatchTransferAndPack(exp);

    FrameSlot &slot = exp->slots[exp->submitted % Exporter::SLOT_COUNT];
    exp->context->CopyResource(slot.stagingPlanes.Get(), exp->gpuPlanes.Get());
    exp->context->Flush();
    slot.index = exp->submitted++;
    return true;
}

extern "C" bool video_finish(void *handle, void *context, char *error) {
    auto *exp = static_cast<Exporter *>(handle);
    while (exp->written < exp->submitted) {
        if (!appendOldestFrame(exp, context, error)) {
            return false;
        }
    }
    return true;
}

extern "C" void video_close(void *handle) {
    delete static_cast<Exporter *>(handle);
}

extern "C" bool render_still(int width, int height, const SceneAssets *assets, const void *vertices,
                             size_t count, size_t bytes, unsigned char *rgba, char *error) {
    Exporter exp;
    if (!prepareRenderer(&exp, width, height, assets, error) ||
        !uploadVertices(&exp, vertices, bytes, error)) {
        return false;
    }

    drawPlayfield(&exp, count);

    D3D11_TEXTURE2D_DESC stageDesc = {};
    stageDesc.Width = static_cast<UINT>(width);
    stageDesc.Height = static_cast<UINT>(height);
    stageDesc.MipLevels = 1;
    stageDesc.ArraySize = 1;
    stageDesc.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
    stageDesc.SampleDesc.Count = 1;
    stageDesc.Usage = D3D11_USAGE_STAGING;
    stageDesc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;

    ComPtr<ID3D11Texture2D> staging;
    HRESULT hr = exp.device->CreateTexture2D(&stageDesc, nullptr, staging.ReleaseAndGetAddressOf());
    if (FAILED(hr)) {
        return failHr(error, "Cannot allocate still staging texture", hr);
    }

    exp.context->CopyResource(staging.Get(), exp.colorTex.Get());

    D3D11_MAPPED_SUBRESOURCE mapped = {};
    hr = exp.context->Map(staging.Get(), 0, D3D11_MAP_READ, 0, &mapped);
    if (FAILED(hr)) {
        return failHr(error, "Cannot map still staging texture", hr);
    }

    size_t rowBytes = static_cast<size_t>(width) * 4;
    const auto *src = static_cast<const unsigned char *>(mapped.pData);
    for (int y = 0; y < height; ++y) {
        std::memcpy(rgba + y * rowBytes, src + y * mapped.RowPitch, rowBytes);
    }
    exp.context->Unmap(staging.Get(), 0);
    return true;
}
