// post.slang — HDR composite: glow, underwater shafts + grade, waterline wobble, ACES, grain (DESIGN §4.5, §6).

#include "common.slang"

[[vk::binding(1, 0)]] Texture2D sceneTex;
[[vk::binding(2, 0)]] SamplerState linearSamp;

struct PostVSOut {
    float4 pos : SV_Position;
    float2 uv : TEXCOORD0;
};

[shader("vertex")]
PostVSOut postVS(uint vid : SV_VertexID) {
    PostVSOut o;
    float2 uv = float2((vid << 1) & 2, vid & 2);
    o.uv = uv;
    o.pos = float4(uv * 2.0 - 1.0, 0.0, 1.0);
    return o;
}

float3 acesFilm(float3 x) {
    float a = 2.51;
    float b = 0.03;
    float c = 2.43;
    float d = 0.59;
    float e = 0.14;
    return saturate((x * (a * x + b)) / (x * (c * x + d) + e));
}

[shader("fragment")]
float4 postFS(PostVSOut inp) : SV_Target {
    float2 uv = inp.uv;
    float t = frame.misc.x;
    float uw = saturate(frame.misc.y);
    float wl = saturate(frame.misc.z);      // 1.0 exactly at the waterline crossing
    float exposure = frame.misc.w;
    float3 camPos = frame.cameraPos.xyz;
    float3 sunDir = normalize(frame.sunDir.xyz);

    // Waterline crossing: gentle wobble + foam swell.
    float wlCross = wl * wl * wl;
    uv += wlCross * float2(sin(uv.y * 28.0 + t * 5.0), cos(uv.x * 22.0 - t * 4.0)) * 0.0038;
    uv = saturate(uv);
    float2 c = uv - 0.5;

    // Chromatic fringe grows underwater and at the surface crossing.
    float ca = 0.0010 + uw * 0.0016 + wlCross * 0.0045;
    float3 col;
    col.r = sceneTex.Sample(linearSamp, 0.5 + c * (1.0 + ca)).r;
    col.g = sceneTex.Sample(linearSamp, uv).g;
    col.b = sceneTex.Sample(linearSamp, 0.5 + c * (1.0 - ca)).b;

    // Cheap bright-pass glow.
    float2 px = frame.viewport.zw;
    float2 o1 = float2(5.0, 0.0) * px * 2.2;
    float2 o2 = float2(-5.0, 0.0) * px * 2.2;
    float2 o3 = float2(0.0, 5.0) * px * 2.2;
    float2 o4 = float2(0.0, -5.0) * px * 2.2;
    float2 o5 = float2(3.5, 3.5) * px * 2.2;
    float2 o6 = float2(-3.5, -3.5) * px * 2.2;
    float3 glow = float3(0.0, 0.0, 0.0);
    glow += max(sceneTex.Sample(linearSamp, saturate(uv + o1)).rgb - 0.85, 0.0);
    glow += max(sceneTex.Sample(linearSamp, saturate(uv + o2)).rgb - 0.85, 0.0);
    glow += max(sceneTex.Sample(linearSamp, saturate(uv + o3)).rgb - 0.85, 0.0);
    glow += max(sceneTex.Sample(linearSamp, saturate(uv + o4)).rgb - 0.85, 0.0);
    glow += max(sceneTex.Sample(linearSamp, saturate(uv + o5)).rgb - 0.85, 0.0);
    glow += max(sceneTex.Sample(linearSamp, saturate(uv + o6)).rgb - 0.85, 0.0);
    col += glow * 0.10;

    float aspect = frame.viewport.x * frame.viewport.w;

    // Underwater: god-ray shafts, teal absorption grade.
    if (uw > 0.001) {
        float2 ndc = uv * 2.0 - 1.0;
        float4 fp = mul(frame.invViewProj, float4(ndc, 0.0, 1.0));
        float3 vdir = normalize(fp.xyz / fp.w - camPos);
        float sh = fbm3(float2(uv.x * (4.0 + aspect * 2.0) + t * 0.02, uv.y * 3.0 - t * 0.035 + 1.7));
        float sh2 = fbm3(float2(uv.x * (9.0 + aspect * 3.0) - t * 0.03, uv.y * 1.4 - t * 0.05 + 4.2));
        float shafts = pow(saturate(sh * 1.25 - 0.28), 3.0) * (0.55 + 0.45 * sh2);
        float upMask = smoothstep(-0.25, 0.75, vdir.y + 0.35 * saturate(dot(vdir, sunDir)));
        col += float3(0.50, 0.62, 0.48) * shafts * upMask * 0.42 * uw;
        col *= lerp(float3(1.0, 1.0, 1.0), float3(0.86, 1.00, 1.05), uw);
        col = pow(max(col, 0.0), float3(1.0 - 0.06 * uw));
    } else {
        // Golden-hour warmth above water.
        col *= float3(1.05, 1.01, 0.95);
    }

    // Surface-crossing foam band (brief, only while passing through y=0).
    float band = wl * wl * wl * wl * wl * wl;
    float foamN = vnoise(float2(uv.x * 18.0 + aspect * 8.0, uv.y * 44.0 + t * 2.0));
    float lineY = 0.5 + sin(uv.x * 9.0 + t * 3.0) * 0.035;
    float foamLine = smoothstep(0.0, 0.045, 0.045 - abs(uv.y - lineY));
    col += float3(0.82, 0.90, 0.88) * foamLine * band * (0.35 + 0.65 * foamN) * 0.55;

    col *= exposure;
    float3 mapped = acesFilm(col);

    // Vignette + film grain + gamma.
    float vig = 1.0 - 0.30 * pow(length(c * float2(1.0, 0.82)) * 1.22, 2.2);
    mapped *= saturate(vig);
    float grain = hash12(uv * frame.viewport.xy + float2(t * 61.0, t * 17.0)) - 0.5;
    mapped += grain * 0.014;
    float3 outCol = pow(saturate(mapped), float3(1.0 / 2.2));
    return float4(outCol, 1.0);
}
