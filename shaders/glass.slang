// glass.slang — crystal-clear cylindrical arena wall: fresnel reflection, top rim glow,
// faint crystal seams + caustic streaks, underwater tint and fog (DESIGN §4.8).

#include "common.slang"

struct GlassVSIn {
    [[vk::location(0)]] float2 thetaY;   // x = angle rad, y = world height
};

struct GlassVSOut {
    float4 pos : SV_Position;
    float3 worldPos : TEXCOORD0;
    float3 normal : TEXCOORD1;
    float theta : TEXCOORD2;
};

[shader("vertex")]
GlassVSOut glassVS(GlassVSIn vin) {
    GlassVSOut o;
    float R = frame.arena.x;
    float c = cos(vin.thetaY.x);
    float s = sin(vin.thetaY.x);
    float3 wp = float3(c * R, vin.thetaY.y, s * R);
    o.worldPos = wp;
    o.normal = float3(c, 0.0, s);
    o.theta = vin.thetaY.x;
    o.pos = mul(frame.viewProj, float4(wp, 1.0));
    return o;
}

struct GlassFSIn {
    float4 pos : SV_Position;
    float3 worldPos : TEXCOORD0;
    float3 normal : TEXCOORD1;
    float theta : TEXCOORD2;
};

[shader("fragment")]
float4 glassFS(GlassFSIn inp) : SV_Target {
    float3 wp = inp.worldPos;
    float3 cam = frame.cameraPos.xyz;
    float3 V = normalize(cam - wp);
    float3 N = normalize(inp.normal);
    float3 sunDir = normalize(frame.sunDir.xyz);
    float3 sunLight = frame.sunColor.rgb * frame.sunColor.w;
    float t = frame.misc.x;
    float uw = saturate(frame.misc.y);
    float dist = length(cam - wp);

    float ndv = abs(dot(N, V));
    float fres = pow(1.0 - saturate(ndv), 4.0);

    // Above-water: clear glass reflecting the golden sky.
    float3 reflDir = reflect(-V, N);
    reflDir.y = abs(reflDir.y);
    float3 refl = skyColor(reflDir, sunDir);
    float3 aboveCol = lerp(float3(0.42, 0.72, 0.86) * 0.9, refl, saturate(0.28 + 0.62 * fres));
    float aboveA = 0.040 + 0.44 * fres;

    // Sun glint.
    float3 H = normalize(sunDir + V);
    float glint = pow(saturate(dot(N, H)), 700.0) * 14.0;
    aboveCol += sunLight * glint * 0.45;
    aboveA += saturate(glint) * 0.35;

    // Glowing top rim (the lip of the impossible aquarium).
    float lip = frame.arena.y - wp.y;
    float rimWide = smoothstep(6.0, 0.0, lip);
    float rimTight = smoothstep(1.3, 0.0, lip);
    aboveCol += float3(0.50, 0.86, 1.0) * (rimWide * 0.50 + rimTight * 1.75);
    aboveA += rimWide * 0.28 + rimTight * 0.42;

    // Crystal panel seams + faint drifting caustic streaks.
    float seam = pow(abs(sin(inp.theta * 24.0)), 120.0);
    float2 gp = float2(inp.theta * 10.0, wp.y * 0.06 - t * 0.05);
    float streak = smoothstep(0.50, 0.9, fbm3(gp)) * (0.35 + 0.65 * fres);
    aboveCol += float3(0.25, 0.55, 0.65) * streak * 0.55 + float3(0.55, 0.85, 0.95) * seam * 0.28;
    aboveA += streak * 0.10 + seam * 0.12;
    aboveA = saturate(aboveA);

    // Underwater: deeper teal glass, still rim-lit.
    float3 underCol = lerp(float3(0.030, 0.220, 0.280), float3(0.12, 0.42, 0.50), fres);
    float underA = 0.10 + 0.48 * fres + rimWide * 0.18;
    underCol += float3(0.30, 0.70, 0.80) * (rimWide * 0.55 + seam * 0.14)
              + float3(0.04, 0.14, 0.14) * streak * 0.65;
    underA = saturate(underA);

    float3 col = lerp(aboveCol, underCol, uw);
    float alpha = lerp(aboveA, underA, uw);

    if (uw > 0.01) {
        col = applyWater(col, wp, cam, uw);
        alpha = lerp(alpha, 0.02, 0.9 * uw);
    } else {
        float hz = 1.0 - exp(-dist * 0.000085);
        float3 hazeCol = skyColor(normalize(float3(-V.x, 0.018, -V.z)), sunDir);
        col = lerp(col, hazeCol, saturate(hz * 0.93));
        alpha *= 1.0 - hz * 0.70;
    }
    return float4(col, alpha);
}
