// Hintergrund und Sanduhr. Alles wird pro Bildpunkt berechnet, es gibt keine Bilder.
struct U {
    size: vec2f, time: f32, flow: f32,       // flow läuft nur, wenn Sand fließt
    center: vec2f, scale: f32, angle: f32,   // scale = halbe Höhe in Punkten, 0 = keine Sanduhr
    top: f32, bottom: f32, stream: f32, hover: f32,
    burst: f32, wave: f32, line: f32, still: f32,
    ring: vec4f,                             // Mitte und halbe Größe der VPN-Anzeige
    vpn: vec4f,                              // 0 = rot, 1 = grün
    tint: vec4f,                             // a = Stärke der Einfärbung
    speed: array<vec4f, 16>,
};
@group(0) @binding(0) var<uniform> u: U;

struct V { @builtin(position) pos: vec4f, @location(0) uv: vec2f };
@vertex fn vs(@builtin(vertex_index) i: u32) -> V {
    let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return V(vec4f(p.x * 2.0 - 1.0, 1.0 - p.y * 2.0, 0.0, 1.0), p);
}

const BLUE = vec3f(0.25, 0.72, 1.0);
const VIOLET = vec3f(0.42, 0.27, 1.0);
const PINK = vec3f(1.0, 0.32, 0.72);
const PEACH = vec3f(1.0, 0.72, 0.45);

fn hash(p: vec2f) -> f32 {
    var q = fract(p * vec2f(0.1031, 0.11369));
    q += dot(q, q.yx + 33.33);
    return fract((q.x + q.y) * q.x * 7.13);
}
fn noise(p: vec2f) -> f32 {
    let i = floor(p); let f = fract(p); let s = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash(i), hash(i + vec2f(1.0, 0.0)), s.x), mix(hash(i + vec2f(0.0, 1.0)), hash(i + vec2f(1.0, 1.0)), s.x), s.y);
}
fn fbm(p0: vec2f) -> f32 {
    var p = p0; var a = 0.5; var v = 0.0;
    for (var i = 0; i < 4; i++) { v += a * noise(p); p = mat2x2f(1.6, 1.2, -1.2, 1.6) * p + 3.7; a *= 0.5; }
    return v;
}
fn stars(p: vec2f, density: f32) -> f32 {
    let c = floor(p); let r = hash(c + 7.0);
    let at = vec2f(hash(c + 1.3), hash(c + 9.1)) * 0.7 + 0.15;
    let twinkle = 0.55 + 0.45 * sin(u.time * (0.6 + 2.0 * r) + r * 40.0);
    return step(1.0 - density, r) * smoothstep(0.13, 0.0, length(fract(p) - at)) * twinkle;
}
fn space(p: vec2f) -> vec3f {
    let q = p / max(u.size.x, 1.0);
    let t = u.time * 0.025;
    let a = fbm(q * 2.6 + vec2f(t, -t * 0.7));
    let b = fbm(q * 2.1 + vec2f(-t, t) + 11.0);
    var c = mix(vec3f(0.018, 0.02, 0.05), vec3f(0.035, 0.025, 0.085), p.y / u.size.y);
    c += VIOLET * 0.20 * smoothstep(0.42, 0.85, a) + BLUE * 0.13 * smoothstep(0.45, 0.85, b);
    c += vec3f(0.75, 0.85, 1.0) * (stars(p / 26.0, 0.16) * 0.55 + stars(p / 13.0 + 40.0, 0.05) * 0.4);
    return c;
}

// Halbe Breite des Glases auf Höhe y. Muss zu `profile` in szene.rs passen.
fn prof(y: f32) -> f32 {
    let a = abs(y); var s: f32;
    if (a < 0.55) { let t = a / 0.55; s = t * t * (3.0 - 2.0 * t); }
    else { let t = min((a - 0.55) / 0.45, 1.0); s = sqrt(max(1.0 - t * t * t, 0.0)); }
    return 0.035 + 0.50 * s;
}
fn glass(q: vec2f) -> f32 {
    let g = clamp((prof(q.y + 0.004) - prof(q.y - 0.004)) / 0.008, -5.0, 5.0);
    return max(max((abs(q.x) - prof(q.y)) / sqrt(1.0 + g * g), abs(q.y) - 1.0), abs(q.x) - 0.535);
}
fn speed_at(x: f32) -> f32 {
    let i = clamp(x, 0.0, 1.0) * 62.99; let k = u32(i); let f = fract(i);
    let a = u.speed[k / 4u][k % 4u]; let b = u.speed[(k + 1u) / 4u][(k + 1u) % 4u];
    return mix(a, b, f * f * (3.0 - 2.0 * f));
}

fn sand(q: vec2f) -> vec3f {
    let t = u.flow * 0.10 + u.time * 0.03 * (1.0 - u.still);
    let w = vec2f(fbm(q * 2.2 + vec2f(0.0, t * 2.0)), fbm(q * 2.2 + vec2f(5.2, -t)));
    let n = fbm(q * 2.6 + w * 2.2 + vec2f(t, t * 1.4));
    var c = mix(VIOLET * 0.42, BLUE * 0.85, smoothstep(0.30, 0.66, n));
    c = mix(c, PINK * 0.95, smoothstep(0.36, 0.68, w.x) * 0.9);
    c = mix(c, PEACH, smoothstep(0.48, 0.74, w.y) * 0.8);
    // Lichtfäden, die durch den Sand ziehen
    let r = 1.0 - abs(2.0 * fbm(q * 3.0 + w * 1.6 - vec2f(t * 1.7, t)) - 1.0);
    c += vec3f(0.65, 0.88, 1.0) * pow(r, 14.0) * 0.75;
    c += vec3f(1.0) * (stars(q * 22.0 + vec2f(0.0, t * 6.0), 0.30) * 0.9 + stars(q * 44.0 + vec2f(t * 5.0, 0.0), 0.22) * 0.5);
    let grain = hash(floor(q * 210.0));
    return c * (0.84 + 0.30 * grain);
}
fn curve(q: vec2f, lo: f32, hi: f32) -> vec3f {
    let h = hi - lo;
    let x = (q.x / 0.50 + 1.0) * 0.5;
    let y = lo + h * (0.16 + 0.62 * speed_at(x));
    let slope = h * 0.62 * (speed_at(x + 0.012) - speed_at(x - 0.012)) / 0.024;
    let d = abs(q.y - y) / sqrt(1.0 + slope * slope);
    let comet = exp(-pow((fract(u.time * 0.22) * 1.3 - 0.15 - x) * 9.0, 2.0));
    let k = u.line * smoothstep(0.10, 0.34, h);
    let below = step(q.y, y) * exp(-(y - q.y) * 7.0);
    return (vec3f(1.0) * 1.3 * smoothstep(0.016, 0.005, d) + vec3f(0.55, 0.9, 1.0) * (exp(-d * 20.0) * (0.75 + 1.3 * comet) + below * 0.22)) * k;
}

// VPN-Anzeige: Umlaufbahn aus Licht um den Text, darin ein farbiger Nebel. Ergebnis: Licht und Deckkraft.
fn orbit(p: vec2f) -> vec4f {
    let c = mix(vec3f(1.0, 0.07, 0.13), vec3f(0.10, 1.0, 0.52), u.vpn.x);
    let pulse = mix(0.80 + 0.20 * sin(u.time * 3.2), 1.0, u.vpn.x);
    var light = vec3f(0.0); var cover = 0.0;
    let o = p - u.ring.xy;
    for (var i = 0; i < 2; i++) {
        let k = f32(i); let a = k * 0.075 - 0.0; let s = sin(a); let co = cos(a);
        let q = vec2f(co * o.x + s * o.y, -s * o.x + co * o.y);
        let half = u.ring.zw * vec2f(1.0 + 0.03 * k, 1.0 - 0.10 * k);
        let e = q / half; let r = max(length(e), 0.001);
        let d = r * (r - 1.0) / max(length(e / half), 0.0001); // Abstand zur Bahn in Punkten
        let turn = atan2(e.y, e.x) - u.time * (0.55 - 1.0 * k);
        let comet = pow(0.5 + 0.5 * cos(turn), 26.0) + 0.7 * pow(0.5 - 0.5 * cos(turn), 60.0);
        let weight = mix(1.0, 0.35, k);
        light += c * (exp(-abs(d) / 5.0) * 0.75 + exp(-abs(d) / 20.0) * 0.30) * weight * pulse;
        light += mix(c, vec3f(1.0), 0.6) * smoothstep(1.7, 0.4, abs(d)) * weight * pulse;
        light += mix(c, vec3f(1.0), 0.75) * comet * exp(-abs(d) / 3.6) * 1.8 * weight;
        if (k == 0.0) {
            let m = smoothstep(1.0, -3.0, d);
            let n = fbm(o / 70.0 + vec2f(u.time * 0.10, u.time * 0.04));
            light += c * m * (0.13 + 0.42 * smoothstep(0.35, 0.80, n)) * pulse * 0.75;
            cover = m * 0.75;
        }
    }
    // Lichtkegel nach unten zur Sanduhr
    let down = o.y - u.ring.w;
    light += c * smoothstep(0.0, 6.0, down) * exp(-max(down, 0.0) / 34.0) * exp(-pow(o.x / (90.0 + down * 0.7), 2.0)) * 0.26 * pulse;
    return vec4f(light, cover);
}

@fragment fn fs(v: V) -> @location(0) vec4f {
    let p = v.uv * u.size;
    var col = space(p);
    let vpn = orbit(p);
    col = col * (1.0 - vpn.a) + vpn.rgb;
    if (u.scale > 1.0) {
        let o = (p - u.center) / u.scale * vec2f(1.0, -1.0);
        let c = cos(u.angle); let s = sin(u.angle);
        let q = vec2f(c * o.x + s * o.y, -s * o.x + c * o.y);
        let px = 1.2 / u.scale;
        let d = glass(q);
        var hg = vec3f(0.0); // Licht der Sanduhr, additiv
        var body = 0.0;      // wie stark der Hintergrund verdeckt ist

        // Schein nach außen und auf den Boden
        let halo = exp(-max(length(o * vec2f(1.25, 0.8)) - 0.25, 0.0) * 3.2);
        let drift = 0.5 + 0.5 * sin(o.y * 1.6 + u.time * 0.35);
        hg += mix(VIOLET, mix(BLUE, PINK, drift), 0.6) * halo * (0.20 + 0.16 * u.hover + 0.10 * u.stream);
        hg += mix(BLUE, VIOLET, 0.4) * 0.34 * exp(-dot((o + vec2f(0.0, 1.17)) * vec2f(2.4, 16.0), (o + vec2f(0.0, 1.17)) * vec2f(2.4, 16.0)));

        if (d < 0.0) {
            let w = prof(q.y);
            let round = sqrt(max(1.0 - pow(q.x / w, 2.0), 0.0));
            hg += vec3f(0.10, 0.13, 0.26) * (0.35 + 0.4 * (1.0 - round));
            body = 0.35;
            let inner = smoothstep(-0.032, -0.032 - px * 1.5, d);
            let ripple = 0.006 * sin(q.x * 24.0 + u.flow * 2.4) * u.stream;
            let deep = smoothstep(0.02, 0.35, u.top);
            let ys_top = u.top - 0.13 * exp(-q.x * q.x * 26.0) * deep * u.stream + ripple;
            let tall = smoothstep(-0.97, -0.70, u.bottom);
            let ys_bot = u.bottom + (0.11 * exp(-q.x * q.x * 17.0) - 0.035) * tall * (0.35 + 0.65 * u.stream) + ripple;
            var m = 0.0; var edge = 0.0;
            if (q.y >= 0.0) { m = smoothstep(px, -px, q.y - ys_top); edge = ys_top - q.y; }
            else { m = smoothstep(px, -px, q.y - ys_bot); edge = ys_bot - q.y; }
            m *= inner;
            if (m > 0.0) {
                var sc = sand(q) * (0.42 + 0.72 * round);
                sc += vec3f(0.8, 0.92, 1.0) * exp(-max(edge, 0.0) * 34.0) * 0.55; // leuchtende Oberfläche
                if (q.y < 0.0) { sc += curve(q, -0.93, u.bottom); } else { sc += curve(q, 0.20, u.top); }
                hg = mix(hg, sc, m); body = max(body, m);
            }
            // Strahl aus Lichtkörnern und kleine Spritzer beim Auftreffen
            if (u.stream > 0.0 && q.y < min(u.top, 0.08) && q.y > ys_bot) {
                let wd = 0.006 + 0.010 * u.stream + 0.004 * sin(q.y * 9.0 - u.flow * 5.0);
                let g = 0.55 + 0.9 * hash(vec2f(floor(q.x * 260.0), floor((q.y + u.flow * 0.9) * 90.0)));
                let core = smoothstep(wd, wd * 0.3, abs(q.x)) * g;
                let c2 = mix(BLUE, mix(PINK, PEACH, 0.5 + 0.5 * sin(q.y * 5.0 + u.flow * 2.0)), 0.55);
                hg += (mix(c2, vec3f(1.0), 0.55) * core * 1.3 + c2 * exp(-abs(q.x) * 32.0) * 0.55) * u.stream * inner;
                for (var i = 0; i < 9; i++) {
                    let k = f32(i); let life = fract(u.flow * 0.75 + hash(vec2f(k, 3.0)));
                    let vx = (hash(vec2f(k, 8.0)) - 0.5) * 0.55;
                    let at = vec2f(vx * life, u.bottom + 0.08 + life * 0.26 - life * life * 0.40);
                    hg += mix(PEACH, BLUE, hash(vec2f(k, 5.0))) * exp(-length(q - at) * 95.0) * (1.0 - life) * 1.6 * u.stream * inner;
                }
            }
            // Schwebender Staub im leeren Teil
            hg += vec3f(0.6, 0.75, 1.0) * stars(q * 13.0 + vec2f(sin(u.time * 0.2), u.time * 0.10), 0.18) * 0.35 * inner * (1.0 - m);
        }

        // Glas: schillernder Rand, Glanzlichter
        let hue = 0.5 + 0.5 * sin(q.y * 2.6 + q.x * 2.0 + u.time * 0.4);
        let iris = mix(mix(BLUE, VIOLET, hue), PINK, smoothstep(0.55, 1.0, hue));
        let inside = step(d, 0.0);
        hg += iris * exp(-abs(d + 0.012) * 70.0) * (0.75 + 0.5 * u.hover);
        hg += vec3f(0.92, 0.97, 1.0) * smoothstep(px * 1.4, 0.0, abs(d + 0.004)) * 0.55;
        hg += iris * inside * pow(clamp(1.0 + d / 0.17, 0.0, 1.0), 3.0) * 0.26;
        let shine = exp(-pow((d + 0.075) / 0.013, 2.0));
        hg += vec3f(1.0) * inside * shine * (smoothstep(-0.05, -0.30, o.x) * smoothstep(0.28, 0.42, abs(o.y)) * smoothstep(0.86, 0.66, abs(o.y)) * 0.55
            + smoothstep(0.12, 0.34, o.x) * smoothstep(0.44, 0.50, abs(o.y)) * smoothstep(0.66, 0.58, abs(o.y)) * 0.22);

        // Fassung oben und unten: zwei Lichtscheiben
        let e = vec2f(max(abs(q.x) - 0.33, 0.0), abs(q.y) - 1.035);
        let ring = length(e) - 0.017;
        hg = mix(hg, mix(iris, vec3f(1.0), 0.45) * 0.95, smoothstep(px, -px, ring));
        body = max(body, smoothstep(px, -px, ring));
        hg += iris * exp(-max(ring, 0.0) * 24.0) * 0.38;

        // VPN verbunden: Lichtwelle läuft einmal hoch
        if (u.wave >= 0.0) {
            let y = mix(-1.5, 1.5, u.wave);
            hg += vec3f(0.45, 1.0, 0.75) * exp(-pow((o.y - y) * 6.0, 2.0)) * (exp(-abs(d) * 14.0) * 1.3 + 0.10 * exp(-abs(o.x) * 2.0)) * (1.0 - u.wave * 0.4);
        }
        // Einfärben: rot ohne VPN, grün wenn fertig, grau bei Pause
        let lum = dot(hg, vec3f(0.35, 0.45, 0.20));
        hg = mix(hg, u.tint.rgb * lum * 1.7, u.tint.a);

        // Fertig: Ring und Funken
        if (u.burst >= 0.0) {
            let b = u.burst; let r = length(o); let fade = pow(1.0 - b, 1.6);
            hg += mix(vec3f(0.4, 1.0, 0.75), BLUE, b) * exp(-pow((r - b * 2.3) * 17.0, 2.0)) * fade;
            for (var i = 0; i < 26; i++) {
                let k = f32(i); let a = hash(vec2f(k, 1.7)) * 6.2832; let sp = 0.7 + 1.5 * hash(vec2f(k, 4.1));
                let at = vec2f(cos(a), sin(a)) * sp * (1.0 - pow(1.0 - b, 2.5)) - vec2f(0.0, b * b * 0.5);
                hg += mix(PEACH, mix(BLUE, PINK, hash(vec2f(k, 2.2))), 0.6) * exp(-length(o - at) * 60.0) * 2.2 * fade;
            }
        }
        col = col * (1.0 - body) + hg;
    }
    // Sanftes Abdunkeln zum Weißpunkt und Rauschen gegen Farbstufen
    col = 1.0 - exp(-col * 1.25);
    return vec4f(col + (hash(v.pos.xy) - 0.5) / 255.0, 1.0);
}
