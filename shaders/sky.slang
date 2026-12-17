// sky.slang — procedural golden-hour sky with clouds + underwater backdrop (DESIGN §4.7).

#include "common.slang"

struct SkyVSOut {
    float4 pos : SV_Position;
    float2 uv : TEXCOORD0;
};

[shader("vertex")]
SkyVSOut skyVS(uint vid : SV_VertexID) {
    SkyVSOut o;
    float2 uv = float2((vid << 1) & 2, vid & 2);
    o.uv = uv;
    o.pos = float4(uv * 2.0 - 1.0, 0.0, 1.0);
    return o;
}

float3 skyWithClouds(float3 dir, float3 sunDir, float t) {
    float3 col = skyColor(dir, sunDir);
    if (dir.y > 0.012) {
        float fadeH = smoothstep(0.012, 0.17, dir.y);
        float sd = saturate(dot(dir, sunDir));

        // Cumulus layer mapped onto a high plane.
        float2 uv = dir.xz / (dir.y + 0.14);
        float2 p = uv * 0.55 + float2(t * 0.0065, t * 0.0028);
        float n = fbm4(p + fbm3(p * 0.55 + float2(3.2, 1.7)) * 0.75);
        float cov = smoothstep(0.47, 0.78, n);
        float3 cloudLit = lerp(float3(0.44, 0.42, 0.56), float3(1.32, 0.88, 0.62),
                               smoothstep(0.45, 0.92, n) * (0.40 + 0.60 * sd));
        cloudLit += float3(1.20, 0.66, 0.32) * pow(sd, 7.0) * 0.75;
        col = lerp(col, cloudLit, cov * fadeH * 0.86);

        // High cirrus streaks.
        float2 q = float2(uv.x * 1.15 + uv.y * 0.35, uv.y * 0.42 - uv.x * 0.11) * 1.35
                   + float2(t * 0.004, 0.0);
        float cir = smoothstep(0.52, 0.86, fbm3(q));
        col = lerp(col, float3(1.08, 0.80, 0.64),
                   cir * fadeH * 0.40 * smoothstep(0.04, 0.32, dir.y));
    }
    return col;
}

float3 underwaterBackdrop(float3 dir, float3 sunDir) {
    float up = dir.y;
    float3 deep = float3(0.006, 0.058, 0.090);
    float3 mid = float3(0.020, 0.170, 0.230);
    float3 col = lerp(deep, mid, smoothstep(-0.65, 0.55, up));
    float win = smoothstep(0.22, 0.80, up);
    float3 sky = skyColor(normalize(float3(dir.x * 0.65, 0.42, dir.z * 0.65)), sunDir);
    col = lerp(col, sky * float3(0.72, 0.93, 1.00) * 0.90, win * 0.80);
    // Soft sun shafts fanning through the surface.
    float3 flatDir = normalize(float3(dir.x, 0.06, dir.z));
    float3 flatSun = normalize(float3(sunDir.x, 0.06, sunDir.z));
    float rays = pow(saturate(dot(flatDir, flatSun)), 3.0);
    col += float3(0.10, 0.22, 0.21) * rays * smoothstep(-0.1, 0.7, up) * 0.55;
    return col;
}

struct SkyFSIn {
    float4 pos : SV_Position;
    float2 uv : TEXCOORD0;
};

[shader("fragment")]
float4 skyFS(SkyFSIn inp) : SV_Target {
    float2 uv = inp.uv;
    float2 ndc = float2(uv.x * 2.0 - 1.0, uv.y * 2.0 - 1.0);
    // Infinite reversed-Z: far plane is clip z = 0.
    float4 far = mul(frame.invViewProj, float4(ndc, 0.0, 1.0));
    float3 camPos = frame.cameraPos.xyz;
    float3 dir = normalize(far.xyz / far.w - camPos);
    float3 sunDir = normalize(frame.sunDir.xyz);
    float t = frame.misc.x;
    float uw = saturate(frame.misc.y);

    float3 above = skyWithClouds(dir, sunDir, t);
    float3 under = underwaterBackdrop(dir, sunDir);
    float3 col = lerp(above, under, uw);
    return float4(col, 1.0);
}
