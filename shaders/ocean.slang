// ocean.slang — camera-centered radial clipmap ocean: Gerstner swell, analytic normals,
// detail ripples, foam, SSS, sky reflection, and a Snell-window underside (DESIGN §4.6).

#include "common.slang"

struct OceanVSIn {
    [[vk::location(0)]] float2 localXZ;
};

struct OceanVSOut {
    float4 pos : SV_Position;
    float3 worldPos : TEXCOORD0;
};

[shader("vertex")]
OceanVSOut oceanVS(OceanVSIn vin) {
    OceanVSOut o;
    float2 worldXZ = frame.cameraPos.xz + vin.localXZ;
    float r2 = dot(vin.localXZ, vin.localXZ);
    float fade = exp(-r2 * 1.1e-7);
    float2 grad;
    float steep;
    float3 disp = gerstnerEval(worldXZ, frame.ocean.w, frame.ocean.x * frame.water2.w, frame.ocean2.x, grad, steep);
    float3 wp = float3(worldXZ.x, 0.0, worldXZ.y) + disp * fade;
    o.worldPos = wp;
    o.pos = mul(frame.viewProj, float4(wp, 1.0));
    return o;
}

struct OceanFSIn {
    float4 pos : SV_Position;
    float3 worldPos : TEXCOORD0;
};

[shader("fragment")]
float4 oceanFS(OceanFSIn inp) : SV_Target {
    float3 wp = inp.worldPos;
    float3 cam = frame.cameraPos.xyz;
    float3 toCam = cam - wp;
    float dist = length(toCam);
    float3 V = toCam / max(dist, 0.0001);
    float3 sunDir = normalize(frame.sunDir.xyz);
    float3 sunLight = frame.sunColor.rgb * frame.sunColor.w;
    float t = frame.ocean.w;
    float uw = saturate(frame.misc.y);
    float chop = frame.ocean.y;

    // --- surface: Gerstner swell + animated detail ripples
    float2 dxz = wp.xz - cam.xz;
    float fade = exp(-dot(dxz, dxz) * 1.1e-7);
    float2 grad;
    float steep;
    float3 disp = gerstnerEval(wp.xz, t, frame.ocean.x * frame.water2.w, frame.ocean2.x, grad, steep);
    grad *= fade;
    steep *= fade;
    float crestHeight = disp.y * fade;

    // Detail ripples are filtered by distance: at grazing angles unfiltered
    // high-frequency normals turn the surface into sparkling static.
    float detailFade = exp(-dist * 0.0065);
    float df = detailFade * (0.30 + 0.70 * fade);
    float2 p1 = wp.xz * float2(0.52, 0.41) + float2(t * 0.24, t * 0.10);
    float2 p2 = wp.xz * float2(1.35, 1.05) + float2(-t * 0.33, t * 0.27);
    float3 n1 = vnoiseD(p1);
    float3 n2 = vnoiseD(p2);
    float3 n3 = vnoiseD(p2 * 2.3 + n1.yz * 1.4);
    float2 dgrad = (n1.yz * float2(0.52, 0.41)
                  + n2.yz * float2(1.35, 1.05) * 0.55
                  + n3.yz * 2.3 * 0.25) * df * frame.water.z;
    float2 totalGrad = grad * (1.0 + chop * 0.35) + dgrad * (0.55 + 0.45 * frame.ocean2.y);

    // --- submarine wake: the hull disturbs the surface when it is close to it
    float3 subC = mul(frame.subModel, float4(0.0, 0.0, 0.0, 1.0)).xyz;
    float2 subD = wp.xz - subC.xz;
    float subDist = length(subD);
    float nearSurf = saturate(1.0 - abs(subC.y) / 4.0);
    float wake = nearSurf * exp(-subDist * subDist * 0.045)
               * (0.35 + 0.65 * saturate(frame.subParams.z / 12.0)) * frame.water.w;
    float2 wakeDir = subD / max(subDist, 0.001);
    float wakeRing = sin(subDist * 2.6 - t * 4.2);
    totalGrad += wakeDir * wakeRing * wake * 0.9;

    // Keep slopes physical: extreme gradients make fresnel flicker at grazing angles.
    totalGrad /= 1.0 + length(totalGrad) * 2.4;

    float3 N = normalize(float3(-totalGrad.x, 1.0, -totalGrad.y));

    // --- foam along folding crests
    float steepN = steep * 5.0;
    float foamTex = vnoise(wp.xz * 0.9 + float2(t * 0.22, -t * 0.17));
    float foamFine = vnoise(wp.xz * 2.9 - float2(t * 0.42, t * 0.19));
    float crest = saturate(steepN + crestHeight * 0.22 - 0.22);
    float foam = smoothstep(0.56, 0.96, crest + (foamTex - 0.5) * 0.58 + (foamFine - 0.5) * 0.28);
    foam *= saturate(frame.ocean.z) * (0.35 + 0.65 * fade);
    float wakeFoam = wake
        * saturate(0.30 + 0.70 * vnoise(wp.xz * 2.6 + float2(t * 0.5, t * 0.4)) + wakeRing * 0.25);
    foam = saturate(foam + wakeFoam * 0.85);

    // --- above-water shading
    float ndv = saturate(dot(N, V));
    float fres = 0.02 + 0.98 * pow(1.0 - ndv, 5.0);
    float reflMix = saturate(fres * frame.water.x);
    float3 R = reflect(-V, N);
    R.y = abs(R.y);
    float3 refl = skyColor(R, sunDir);
    float3 H = normalize(sunDir + V);
    float ndh = saturate(dot(N, H));

    // Sun glitter: a broad sheen plus a sharp lobe that widens and dims with
    // distance so it never aliases into speckle.
    float far = saturate(dist / 700.0);
    float sharp = lerp(1200.0, 120.0, far);
    float glint = pow(ndh, sharp) * lerp(10.0, 2.2, far) * frame.water.y;
    float sparkle = vnoise(wp.xz * 3.2 + float2(t * 0.5, -t * 0.3))
                  * vnoise(wp.xz * 6.5 - float2(t * 0.4, t * 0.2));
    glint *= 0.30 + 0.70 * sparkle;
    float sheen = pow(ndh, 28.0) * 0.16 * frame.water.y;

    // Warm glitter path along the sun azimuth.
    float3 sunAz = normalize(float3(sunDir.x, 0.0, sunDir.z));
    float3 vAz = normalize(float3(-V.x, 0.0, -V.z));
    float path = pow(saturate(dot(vAz, sunAz)), 6.0);
    float3 spec = sunLight * (glint + sheen) * lerp(1.0, 1.30, path)
                + sunLight * float3(1.0, 0.72, 0.42) * pow(ndh, 8.0) * 0.035 * path * frame.water.y;

    // Water body: deep teal, a shallower rim near the camera, and warm
    // subsurface scattering through backlit crests.
    float3 deepC = float3(0.004, 0.042, 0.062);
    float3 shallowC = float3(0.020, 0.165, 0.185);
    float nearRim = (1.0 - fade) * 0.30;
    float3 body = lerp(deepC, shallowC, saturate(N.y * 0.30 + 0.22 + nearRim));
    float sssFacing = pow(saturate(dot(V, -sunDir) * 0.5 + 0.5), 3.0);
    float sss = sssFacing * saturate(crestHeight * 0.8 + 0.30);
    body += float3(0.050, 0.36, 0.30) * sss * 0.80 * saturate(frame.ocean.x);

    float3 above = lerp(body, refl, reflMix) + spec;
    float3 foamCol = float3(0.90, 0.94, 0.92) * (0.24 + sunLight * 0.30);
    above = lerp(above, foamCol, saturate(foam) * 0.9);

    // Horizon haze to hide the clipmap edge.
    float haze = 1.0 - exp(-dist * 0.00032);
    float3 hazeCol = skyColor(normalize(float3(-V.x, 0.02, -V.z)), sunDir);
    above = lerp(above, hazeCol, saturate(haze * 0.95));

    // --- undersea underside: Snell's window, sun shafts, total internal reflection
    float3 rayUp = normalize(wp - cam);
    float cosUp = rayUp.y;
    float win = smoothstep(0.56, 0.73, cosUp + N.x * 0.24 + N.z * 0.24);
    // Turbidity narrows/dims the window; clarity widens it.
    win = pow(saturate(win), clamp(1.0 + (frame.water2.x - 1.0) * 0.9, 0.25, 3.0));
    float3 refrSky = skyColor(normalize(float3(rayUp.x * 1.5, 0.52, rayUp.z * 1.5)), sunDir);
    float3 under = lerp(float3(0.010, 0.085, 0.112), refrSky * float3(0.72, 0.93, 0.99) * 0.88, win);
    float rim = win * (1.0 - win) * 4.0;
    under += float3(0.30, 0.68, 0.74) * rim * 0.55;
    float shimmer = 0.5 + 0.5 * sin(totalGrad.x * 26.0 + totalGrad.y * 21.0 + t * 1.9);
    under += float3(0.020, 0.115, 0.125) * shimmer * (1.0 - win);

    // Downgoing sun shafts: caustic lattice stretched along the sun direction.
    float2 shaftUV = wp.xz * 0.035 + sunDir.xz * (dist * 0.05) + float2(t * 0.04, -t * 0.03);
    float shafts = causticPattern(shaftUV, t * 0.7);
    under += sunLight * float3(0.55, 0.75, 0.70) * shafts * (0.10 + 0.30 * win)
           * frame.water2.y * frame.water2.z;
    under += sunLight * pow(saturate(dot(reflect(-sunDir, N), -rayUp)), 48.0) * win * 0.45;

    // Light dies with distance: blend into the deep.
    float deepFade = saturate(1.0 - exp(-dist * 0.010));
    under = lerp(under, float3(0.003, 0.022, 0.034), deepFade * 0.45);

    float3 col = lerp(above, under, uw);
    col = applyWater(col, wp, cam, uw);
    return float4(col, 1.0);
}
