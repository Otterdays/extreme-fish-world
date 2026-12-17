// ui.slang — egui/dev/HUD triangle pass: texture * vertex color, premultiplied alpha (DESIGN §4.12).

[[vk::binding(0, 0)]] Texture2D uiTex;
[[vk::binding(1, 0)]] SamplerState uiSamp;

struct UiVSIn {
    [[vk::location(0)]] float2 posNdc;
    [[vk::location(1)]] float2 uv;
    [[vk::location(2)]] float4 color;
};

struct UiVSOut {
    float4 pos : SV_Position;
    float2 uv : TEXCOORD0;
    float4 color : TEXCOORD1;
};

[shader("vertex")]
UiVSOut uiVS(UiVSIn vin) {
    UiVSOut o;
    o.pos = float4(vin.posNdc, 0.0, 1.0);
    o.uv = vin.uv;
    o.color = vin.color;
    return o;
}

struct UiFSIn {
    float4 pos : SV_Position;
    float2 uv : TEXCOORD0;
    float4 color : TEXCOORD1;
};

[shader("fragment")]
float4 uiFS(UiFSIn inp) : SV_Target {
    float4 tex = uiTex.Sample(uiSamp, inp.uv);
    return tex * inp.color;
}
