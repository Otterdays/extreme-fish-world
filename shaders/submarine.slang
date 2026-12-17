// submarine.slang — PBR-lite toy submarine: sun, sky ambient, emissive portholes,
// headlight cone, underwater caustics + fog. Propeller spins via mat.w flag (DESIGN §4.9).

#include "common.slang"

struct SubVSIn {
    [[vk::location(0)]] float3 pos;
    [[vk::location(1)]] float3 normal;
    [[vk::location(2)]] float3 color;
    [[vk::location(3)]] float4 mat;   // x rough, y metal, z emissive, w flag (1 prop, 2 lens)
};

struct SubVSOut {
    float4 pos : SV_Position;
    float3 worldPos : TEXCOORD0;
    float3 normal : TEXCOORD1;
    float3 color : TEXCOORD2;
    float4 mat : TEXCOORD3;
};

[shader("vertex")]
SubVSOut subVS(SubVSIn vin) {
    SubVSOut o;
    float3 p = vin.pos;
    float3 n = vin.normal;
    if (vin.mat.w > 0.5 && vin.mat.w < 1.5) {
        // Propeller: spin around local Z at the stern.
        float a = frame.subParams.y;
        float ca = cos(a);
        float sa = sin(a);
        p.xy = float2(p.x * ca - p.y * sa, p.x * sa + p.y * ca);
        n.xy = float2(n.x * ca - n.y * sa, n.x * sa + n.y * ca);
        p.z -= 4.02;
    }
    o.worldPos = mul(frame.subModel, float4(p, 1.0)).xyz;
    o.normal = normalize(mul(frame.subRot, float4(n, 0.0)).xyz);
    o.color = vin.color;
    o.mat = vin.mat;
    o.pos = mul(frame.viewProj, float4(o.worldPos, 1.0));
    return o;
}

struct SubFSIn {
    float4 pos : SV_Position;
    float3 worldPos : TEXCOORD0;
    float3 normal : TEXCOORD1;
    float3 color : TEXCOORD2;
    float4 mat : TEXCOORD3;
};

[shader("fragment")]
float4 subFS(SubFSIn inp) : SV_Target {
    float3 N = normalize(inp.normal);
    float3 V = normalize(frame.cameraPos.xyz - inp.worldPos);
    float3 sunDir = normalize(frame.sunDir.xyz);
    float3 sunLight = frame.sunColor.rgb * frame.sunColor.w;
    float3 albedo = inp.color;
    float rough = saturate(inp.mat.x);
    float metal = saturate(inp.mat.y);
    float emis = inp.mat.z;
    float uw = saturate(frame.misc.y);

    // Waterline interaction: the hull is wet below the surface and carries a foam band
    // where it pierces y = 0 (only visible when surfacing).
    float relY = inp.worldPos.y;
    float wet = smoothstep(0.5, -0.2, relY);
    albedo *= lerp(1.0, 0.86, wet);

    float ndl = saturate(dot(N, sunDir));
    float ndv = saturate(dot(N, V));

    // Sky/ground ambient.
    float3 ambient = lerp(float3(0.035, 0.060, 0.080), float3(0.20, 0.34, 0.48), N.y * 0.5 + 0.5);
    ambient *= 0.80;

    // Blinn-Phong sun lobe.
    float3 H = normalize(sunDir + V);
    float shin = lerp(220.0, 6.0, rough);
    float sp = pow(saturate(dot(N, H)), shin) * lerp(2.4, 0.22, rough) * ndl;
    float3 specCol = lerp(float3(1.0, 1.0, 1.0), albedo, metal);

    // Environment reflection.
    float3 envR = reflect(-V, N);
    envR.y = abs(envR.y);
    float fres = 0.04 + 0.96 * pow(1.0 - ndv, 5.0);

    float3 col = albedo * (ambient + sunLight * ndl) * (1.0 - metal * 0.55);
    col += specCol * sunLight * sp;
    col += skyColor(envR, sunDir) * fres * (1.0 - rough * 0.72) * 0.85;

    // Foam collar where the hull cuts the surface.
    float band = exp(-relY * relY * 22.0);
    float wf = vnoise(inp.worldPos.xz * 4.5 + float2(frame.misc.x * 0.55, -frame.misc.x * 0.4));
    float wf2 = vnoise(inp.worldPos.xz * 11.0 - float2(frame.misc.x * 0.9, frame.misc.x * 0.3));
    float foamBand = band * saturate(wf * 1.15 + wf2 * 0.35 - 0.28);
    col = lerp(col, float3(0.80, 0.90, 0.90) * (0.45 + sunLight * 0.25), foamBand * 0.85);

    // Headlight cone from the bow.
    float3 hlPos = mul(frame.subModel, float4(0.0, -0.25, 3.15, 1.0)).xyz;
    float3 hlDir = normalize(frame.subForward.xyz);
    float3 toP = inp.worldPos - hlPos;
    float hd = length(toP);
    float3 ld = toP / max(hd, 0.001);
    float cone = smoothstep(0.84, 0.975, dot(ld, hlDir));
    float atten = 1.0 / (1.0 + hd * hd * 0.012);
    float hl = cone * atten * frame.subParams.x * smoothstep(0.2, 1.2, hd);
    col += float3(1.0, 0.82, 0.55) * hl * 14.0 * saturate(dot(N, -ld)) * (0.35 + 0.65 * albedo);

    // Emissive windows / lenses.
    float lensFlag = (inp.mat.w > 1.5) ? frame.subParams.x : 1.0;
    col += albedo * emis * 3.2 * lensFlag;

    // Underwater caustic glints on the top surfaces.
    if (uw > 0.01) {
        float ca = causticPattern(inp.worldPos.xz * 0.55 + inp.worldPos.y * 0.23, frame.misc.x);
        col += (sunLight * 0.55 + float3(0.12, 0.28, 0.28)) * ca * saturate(N.y * 0.7 + 0.3)
               * (albedo * 0.5 + 0.02) * uw;
    }

    col = applyWater(col, inp.worldPos, frame.cameraPos.xyz, uw);
    return float4(col, 1.0);
}
