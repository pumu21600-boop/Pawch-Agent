import * as THREE from 'three';
import { EffectComposer } from 'three/addons/postprocessing/EffectComposer.js';
import { RenderPass } from 'three/addons/postprocessing/RenderPass.js';
import { UnrealBloomPass } from 'three/addons/postprocessing/UnrealBloomPass.js';
import { ShaderPass } from 'three/addons/postprocessing/ShaderPass.js';
import { OutputPass } from 'three/addons/postprocessing/OutputPass.js';

(function initHeroAether() {
  const canvas = document.getElementById('heroAether');
  const shade = document.getElementById('aetherShade');
  if (!canvas) {
    document.documentElement.classList.remove('aether-pending');
    return;
  }
  if (document.documentElement.classList.contains('lite')) {
    document.documentElement.classList.remove('aether-pending');
    return;
  }

  const clamp = (v, a, b) => Math.min(Math.max(v, a), b);
  const lerp = (a, b, t) => a + (b - a) * t;
  const TAU = Math.PI * 2;
  const NARROW_Q = window.matchMedia('(max-width: 880px)');

  let isNarrow = NARROW_Q.matches;
  const COMPACT = isNarrow || (navigator.hardwareConcurrency || 8) <= 4;
  let DPR = Math.min(window.devicePixelRatio || 1, isNarrow ? 1.75 : 2);

  let renderer;
  try {
    renderer = new THREE.WebGLRenderer({
      canvas,
      antialias: false,
      alpha: false,
      powerPreference: 'high-performance',
    });
  } catch {
    document.documentElement.classList.remove('aether-pending');
    return;
  }

  renderer.toneMapping = THREE.ACESFilmicToneMapping;
  renderer.toneMappingExposure = 0.78;
  renderer.outputColorSpace = THREE.SRGBColorSpace;

  const scene = new THREE.Scene();
  const camera = new THREE.PerspectiveCamera(46, window.innerWidth / window.innerHeight, 0.05, 500);

  /* ---------- 全屏星云背景 ---------- */
  const bgMat = new THREE.ShaderMaterial({
    depthTest: false,
    depthWrite: false,
    uniforms: {
      uTime: { value: 0 },
      uAspect: { value: window.innerWidth / window.innerHeight },
      uMouse: { value: new THREE.Vector2(0, 0) },
    },
    vertexShader: `
      varying vec2 vUv;
      void main(){
        vUv = uv;
        gl_Position = vec4(position.xy, 1.0, 1.0);
      }`,
    fragmentShader: `
      varying vec2 vUv;
      uniform float uTime;
      uniform float uAspect;
      uniform vec2 uMouse;

      float hash(vec2 p){
        p = fract(p * vec2(234.34, 435.345));
        p += dot(p, p + 34.23);
        return fract(p.x * p.y);
      }
      float vnoise(vec2 p){
        vec2 i = floor(p), f = fract(p);
        vec2 u = f * f * (3.0 - 2.0 * f);
        return mix(mix(hash(i), hash(i + vec2(1.0, 0.0)), u.x),
                   mix(hash(i + vec2(0.0, 1.0)), hash(i + vec2(1.0, 1.0)), u.x), u.y);
      }
      float fbm(vec2 p){
        float s = 0.0, a = 0.5;
        mat2 rot = mat2(0.8, 0.6, -0.6, 0.8);
        for (int i = 0; i < 4; i++){
          s += a * vnoise(p);
          p = rot * p * 2.03 + 11.7;
          a *= 0.5;
        }
        return s;
      }

      void main(){
        vec2 uv = vUv;
        vec2 p = (uv - 0.5) * vec2(uAspect, 1.0);
        float t = uTime * 0.016;
        vec2 m = uMouse * 0.045;

        vec2 q = p * 1.25 + m;
        q += 0.22 * vec2(sin(q.y * 2.2 + t * 2.0), cos(q.x * 1.8 - t * 1.6));
        float n1 = fbm(q + vec2(t, -t * 0.6));
        float n2 = fbm(q * 1.9 + vec2(5.2, 1.3) + vec2(-t * 0.8, t));

        float diag = dot(p, vec2(0.62, 0.78));
        float lv = (diag + 0.06) * 2.0 + (n1 - 0.45) * 0.85;
        float band = exp(-lv * lv * 2.4);

        vec3 col = vec3(0.0006, 0.001, 0.0028);
        float glow = smoothstep(0.25, 0.95, n1 * 0.65 + band * 0.55);
        col += vec3(0.07, 0.033, 0.2) * glow * 0.12;
        col += vec3(0.008, 0.13, 0.19) * pow(band, 1.6) * smoothstep(0.35, 0.85, n2) * 0.11;
        col += vec3(0.24, 0.04, 0.16) * pow(band, 3.0) * smoothstep(0.5, 0.95, n2) * 0.08;

        vec2 gc = vec2(0.17, 0.02) + m * 1.6;
        float d = length((p - gc) * vec2(0.85, 1.4));
        float halo = exp(-d * 2.1);
        col += vec3(0.028, 0.036, 0.09) * halo * 0.24;
        col += vec3(0.09, 0.035, 0.11) * halo * halo * smoothstep(0.3, 0.9, n2) * 0.12;

        vec2 sp = uv * vec2(uAspect, 1.0) * 190.0;
        vec2 si = floor(sp);
        float sh = hash(si);
        float star = step(0.996, sh) * smoothstep(0.62, 0.05, length(fract(sp) - 0.5));
        col += vec3(0.72, 0.8, 1.0) * star * (0.3 + 0.7 * hash(si + 3.1)) * (0.65 + 0.35 * sin(uTime * 1.6 + sh * 90.0)) * 0.55;

        col *= 1.0 - 0.76 * smoothstep(0.26, 1.02, length(p));
        gl_FragColor = vec4(col, 1.0);
      }`,
  });
  const bgMesh = new THREE.Mesh(new THREE.PlaneGeometry(2, 2), bgMat);
  bgMesh.frustumCulled = false;
  bgMesh.renderOrder = -1000;
  scene.add(bgMesh);

  /* ---------- 远景星点 ---------- */
  function makeStars(count, rMin, rMax) {
    const pos = new Float32Array(count * 3);
    const col = new Float32Array(count * 3);
    const size = new Float32Array(count);
    const phase = new Float32Array(count);
    const palette = ['#e6edff', '#c6d8ff', '#9fc2ff', '#ffe9c8', '#ffffff', '#cbb8ff'].map((c) => new THREE.Color(c));
    for (let i = 0; i < count; i++) {
      const u = Math.random() * 2 - 1;
      const th = Math.random() * TAU;
      const s = Math.sqrt(1 - u * u);
      const r = rMin + Math.pow(Math.random(), 0.7) * (rMax - rMin);
      pos[i * 3] = s * Math.cos(th) * r;
      pos[i * 3 + 1] = u * r * 0.62;
      pos[i * 3 + 2] = s * Math.sin(th) * r;
      const c = palette[(Math.random() * palette.length) | 0];
      const b = 0.35 + Math.random() * 0.65;
      col[i * 3] = c.r * b;
      col[i * 3 + 1] = c.g * b;
      col[i * 3 + 2] = c.b * b;
      size[i] = Math.random() < 0.07 ? 2.4 + Math.random() * 2.0 : 0.7 + Math.random() * 1.2;
      phase[i] = Math.random();
    }
    const geo = new THREE.BufferGeometry();
    geo.setAttribute('position', new THREE.BufferAttribute(pos, 3));
    geo.setAttribute('aColor', new THREE.BufferAttribute(col, 3));
    geo.setAttribute('aSize', new THREE.BufferAttribute(size, 1));
    geo.setAttribute('aPhase', new THREE.BufferAttribute(phase, 1));
    const mat = new THREE.ShaderMaterial({
      transparent: true,
      depthWrite: false,
      blending: THREE.AdditiveBlending,
      uniforms: { uTime: { value: 0 }, uDpr: { value: DPR } },
      vertexShader: `
        attribute float aSize;
        attribute vec3 aColor;
        attribute float aPhase;
        uniform float uTime;
        uniform float uDpr;
        varying vec3 vColor;
        varying float vTw;
        void main(){
          vec4 mv = modelViewMatrix * vec4(position, 1.0);
          gl_Position = projectionMatrix * mv;
          gl_PointSize = aSize * uDpr;
          vTw = 0.6 + 0.4 * sin(uTime * (0.5 + aPhase * 1.6) + aPhase * 60.0);
          vColor = aColor;
        }`,
      fragmentShader: `
        varying vec3 vColor;
        varying float vTw;
        void main(){
          float d = length(gl_PointCoord - 0.5) * 2.0;
          float a = smoothstep(1.0, 0.0, d);
          a *= a;
          gl_FragColor = vec4(vColor * vTw, a);
        }`,
    });
    const pts = new THREE.Points(geo, mat);
    pts.frustumCulled = false;
    scene.add(pts);
    return mat;
  }
  const starMat = makeStars(COMPACT ? 1400 : 2600, 55, 150);

  /* ---------- 星系粒子数据 ---------- */
  const R = 7.6;
  const N = COMPACT ? 52000 : 132000;
  const posA = new Float32Array(N * 3);
  const colA = new Float32Array(N * 3);
  const sclA = new Float32Array(N);
  const seedA = new Float32Array(N);
  const gauss = () => (Math.random() + Math.random() + Math.random() + Math.random() - 2) * 1.05;
  const STOPS = [
    [0.0, new THREE.Color('#fff5e2')],
    [0.16, new THREE.Color('#ffd2a0')],
    [0.34, new THREE.Color('#ff8fda')],
    [0.56, new THREE.Color('#b07cff')],
    [0.78, new THREE.Color('#5fa9ff')],
    [1.0, new THREE.Color('#8ff0ff')],
  ].map(([p, c]) => [p, c.r, c.g, c.b]);
  const cCyan = new THREE.Color('#8ff0ff');
  const crCyan = cCyan.r;
  const cgCyan = cCyan.g;
  const cbCyan = cCyan.b;
  const sLen = STOPS.length;

  for (let i = 0; i < N; i++) {
    const pick = Math.random();
    let x, y, z, t, bri, sc;
    if (pick < 0.58) {
      const r = 0.35 + Math.pow(Math.random(), 1.25) * R;
      const arm = Math.floor(Math.random() * 3) * (TAU / 3);
      const ang = arm + Math.log(r + 0.4) * 2.2 + gauss() * (0.12 + 0.034 * r);
      const rr = r + gauss() * 0.3;
      x = Math.cos(ang) * rr;
      z = Math.sin(ang) * rr;
      y = gauss() * (0.07 + 0.5 * Math.exp(-r * 0.45));
      t = clamp((r - 0.3) / R, 0, 1);
      bri = 0.72 + Math.random() * 0.5;
      sc = 0.62 + Math.random() * 0.95;
      if (Math.random() < 0.03) {
        bri = 1.7 + Math.random() * 1.1;
        sc = 2.0 + Math.random() * 1.5;
      }
    } else if (pick < 0.8) {
      const rr = Math.pow(Math.random(), 1.9) * 1.85;
      const uu = Math.random() * 2 - 1;
      const th = Math.random() * TAU;
      const ss = Math.sqrt(1 - uu * uu);
      x = ss * Math.cos(th) * rr;
      z = ss * Math.sin(th) * rr;
      y = uu * rr * 0.72;
      t = clamp(rr / 2.8, 0, 1) * 0.55;
      bri = 1.05 + Math.random() * 0.75;
      sc = 0.7 + Math.random() * 0.9;
    } else {
      const rr = 1.6 + Math.pow(Math.random(), 0.8) * 9.5;
      const uu = Math.random() * 2 - 1;
      const th = Math.random() * TAU;
      const ss = Math.sqrt(1 - uu * uu);
      x = ss * Math.cos(th) * rr;
      z = ss * Math.sin(th) * rr;
      y = uu * rr * 0.52;
      t = 0.36 + Math.random() * 0.56;
      bri = 0.24 + Math.random() * 0.26;
      sc = 0.6 + Math.random() * 0.9;
    }
    const i3 = i * 3;
    posA[i3] = x;
    posA[i3 + 1] = y;
    posA[i3 + 2] = z;
    const tc = t < 0 ? 0 : t > 1 ? 1 : t;
    let rC = STOPS[sLen - 1][1];
    let gC = STOPS[sLen - 1][2];
    let bC = STOPS[sLen - 1][3];
    for (let j = 1; j < sLen; j++) {
      const bj = STOPS[j];
      if (tc <= bj[0]) {
        const aj = STOPS[j - 1];
        const f = (tc - aj[0]) / (bj[0] - aj[0]);
        rC = aj[1] + (bj[1] - aj[1]) * f;
        gC = aj[2] + (bj[2] - aj[2]) * f;
        bC = aj[3] + (bj[3] - aj[3]) * f;
        break;
      }
    }
    if (Math.random() < 0.05) {
      rC = (rC + crCyan) * 0.5;
      gC = (gC + cgCyan) * 0.5;
      bC = (bC + cbCyan) * 0.5;
    }
    colA[i3] = rC * bri;
    colA[i3 + 1] = gC * bri;
    colA[i3 + 2] = bC * bri;
    sclA[i] = sc;
    seedA[i] = Math.random();
  }

  const galaxyGeo = new THREE.BufferGeometry();
  galaxyGeo.setAttribute('position', new THREE.BufferAttribute(posA, 3));
  galaxyGeo.setAttribute('aColor', new THREE.BufferAttribute(colA, 3));
  galaxyGeo.setAttribute('aScale', new THREE.BufferAttribute(sclA, 1));
  galaxyGeo.setAttribute('aSeed', new THREE.BufferAttribute(seedA, 1));

  const galaxyMat = new THREE.ShaderMaterial({
    transparent: true,
    depthWrite: false,
    blending: THREE.AdditiveBlending,
    uniforms: {
      uTime: { value: 0 },
      uProj: { value: 1000 },
      uSize: { value: 0.0135 },
      uPulse: { value: 0 },
      uPulseR: { value: 0 },
      uIntro: { value: 0 },
    },
    vertexShader: `
      uniform float uTime;
      uniform float uSize;
      uniform float uProj;
      uniform float uPulse;
      uniform float uPulseR;
      uniform float uIntro;

      attribute float aScale;
      attribute float aSeed;
      attribute vec3 aColor;

      varying vec3 vColor;
      varying float vWave;

      void main(){
        vec3 p = position;

        // 开场：从散乱中旋入（uIntro 0 → 1）
        float ie = 1.0 - uIntro;
        float ia = ie * (0.8 + aSeed * 2.2);
        float ic = cos(ia), is = sin(ia);
        p.xz = mat2(ic, -is, is, ic) * p.xz;
        p *= 1.0 + ie * 1.75;

        // 缓慢漂浮
        float ph = uTime * 0.32 + aSeed * 6.2831;
        p.x += sin(ph * 1.31) * 0.045;
        p.y += cos(ph) * 0.06;
        p.z += sin(ph * 0.87) * 0.045;

        // 冲击波扫过：高亮 + 上掀 + 外推
        float r = length(p.xz);
        float d = uPulseR - r;
        float wave = smoothstep(0.0, 0.25, d) * (1.0 - smoothstep(0.2, 1.7, d)) * uPulse;
        vec2 dir = p.xz / max(r, 0.001);
        p.xz += dir * wave * 0.62;
        p.y += wave * 0.24 * sin(aSeed * 57.0 + uTime * 3.0);

        float tw = 0.82 + 0.18 * sin(uTime * (0.9 + aSeed * 1.6) + aSeed * 43.0);

        vec4 mv = modelViewMatrix * vec4(p, 1.0);
        gl_Position = projectionMatrix * mv;
        float sz = aScale * uSize * uProj / max(-mv.z, 0.05);
        gl_PointSize = clamp(sz, 0.8, 42.0);

        vColor = aColor * tw;
        vWave = wave;
      }`,
    fragmentShader: `
      varying vec3 vColor;
      varying float vWave;
      void main(){
        float d = length(gl_PointCoord - 0.5) * 2.0;
        if (d > 1.0) discard;
        float disc = smoothstep(1.0, 0.0, d);
        float glow = pow(disc, 3.0);
        vec3 col = vColor * (0.34 + 1.75 * glow);
        col += vec3(0.76, 0.9, 1.0) * vWave * (0.7 + 1.9 * glow);
        gl_FragColor = vec4(col * pow(disc, 1.35), 1.0);
      }`,
  });

  const galaxy = new THREE.Group();
  const galaxyPts = new THREE.Points(galaxyGeo, galaxyMat);
  galaxyPts.frustumCulled = false;
  galaxy.add(galaxyPts);
  galaxy.rotation.z = 0.09;
  scene.add(galaxy);

  /* ---------- 光晕贴图 · 核心 · 亮星 · 星环 ---------- */
  function makeGlowTexture() {
    const s = 256;
    const cv = document.createElement('canvas');
    cv.width = cv.height = s;
    const g = cv.getContext('2d');
    const gr = g.createRadialGradient(s / 2, s / 2, 0, s / 2, s / 2, s / 2);
    gr.addColorStop(0.0, 'rgba(255,255,255,1)');
    gr.addColorStop(0.1, 'rgba(255,255,255,0.72)');
    gr.addColorStop(0.28, 'rgba(255,255,255,0.26)');
    gr.addColorStop(0.58, 'rgba(255,255,255,0.06)');
    gr.addColorStop(1.0, 'rgba(255,255,255,0)');
    g.fillStyle = gr;
    g.fillRect(0, 0, s, s);
    const tex = new THREE.CanvasTexture(cv);
    tex.colorSpace = THREE.SRGBColorSpace;
    return tex;
  }
  const glowTex = makeGlowTexture();

  const coreHalo = new THREE.Sprite(
    new THREE.SpriteMaterial({
      map: glowTex,
      color: new THREE.Color('#ffd9a6'),
      transparent: true,
      opacity: 0.34,
      blending: THREE.AdditiveBlending,
      depthWrite: false,
    }),
  );
  coreHalo.scale.setScalar(3.3);
  scene.add(coreHalo);

  const coreHot = new THREE.Sprite(
    new THREE.SpriteMaterial({
      map: glowTex,
      color: new THREE.Color('#fff4e4'),
      transparent: true,
      opacity: 0.68,
      blending: THREE.AdditiveBlending,
      depthWrite: false,
    }),
  );
  coreHot.scale.setScalar(0.95);
  scene.add(coreHot);

  const sparkColors = ['#eaf2ff', '#9fd8ff', '#ffd9a8', '#c8b4ff'];
  const sparks = [];
  for (let i = 0; i < 24; i++) {
    const sp = new THREE.Sprite(
      new THREE.SpriteMaterial({
        map: glowTex,
        color: new THREE.Color(sparkColors[i % 4]),
        transparent: true,
        opacity: 0.35 + Math.random() * 0.35,
        blending: THREE.AdditiveBlending,
        depthWrite: false,
      }),
    );
    const rr = 1.2 + Math.random() * 5.8;
    const an = Math.random() * TAU;
    sp.position.set(Math.cos(an) * rr, (Math.random() - 0.5) * 0.45, Math.sin(an) * rr);
    const sc = 0.07 + Math.random() * 0.16;
    sp.scale.setScalar(sc);
    sp.userData = { base: sc, ph: Math.random() * 10 };
    galaxy.add(sp);
    sparks.push(sp);
  }

  const rings = new THREE.Group();
  scene.add(rings);
  function addRing(radius, color, opacity, rx, rz) {
    const mat = new THREE.MeshBasicMaterial({
      color,
      transparent: true,
      opacity,
      blending: THREE.AdditiveBlending,
      depthWrite: false,
      side: THREE.DoubleSide,
    });
    const mesh = new THREE.Mesh(new THREE.TorusGeometry(radius, 0.0065, 4, 360), mat);
    mesh.rotation.x = Math.PI / 2 + rx;
    mesh.rotation.z = rz;
    rings.add(mesh);
    return mesh;
  }
  const ring1 = addRing(4.1, 0x9ad8ff, 0.18, 0.3, 0.18);
  const ring2 = addRing(5.8, 0xb49eff, 0.14, -0.22, 0.42);
  addRing(7.35, 0xffd4a0, 0.08, 0.12, -0.25);

  const sats = [];
  function addSat(ringMesh, radius, angle0, speed, color, size) {
    const sp = new THREE.Sprite(
      new THREE.SpriteMaterial({
        map: glowTex,
        color: new THREE.Color(color),
        transparent: true,
        blending: THREE.AdditiveBlending,
        depthWrite: false,
      }),
    );
    sp.scale.setScalar(size);
    ringMesh.add(sp);
    sats.push({ sp, radius, angle0, speed });
  }
  addSat(ring1, 4.1, 0.4, 0.32, '#bfe8ff', 0.2);
  addSat(ring2, 5.8, 2.4, -0.22, '#d3c2ff', 0.18);
  addSat(ring2, 5.8, 4.9, -0.22, '#ffe0b5', 0.14);

  /* 冲击波扩散星轨环 */
  const rippleMat = new THREE.MeshBasicMaterial({
    color: 0xd8ecff,
    transparent: true,
    opacity: 0,
    blending: THREE.AdditiveBlending,
    depthWrite: false,
    side: THREE.DoubleSide,
  });
  const ripple = new THREE.Mesh(new THREE.RingGeometry(0.968, 1.0, 200), rippleMat);
  ripple.rotation.x = -Math.PI / 2;
  ripple.position.y = 0.02;
  scene.add(ripple);

  const rippleSoftMat = new THREE.MeshBasicMaterial({
    color: 0x7aa8ff,
    transparent: true,
    opacity: 0,
    blending: THREE.AdditiveBlending,
    depthWrite: false,
    side: THREE.DoubleSide,
  });
  const rippleSoft = new THREE.Mesh(new THREE.RingGeometry(0.915, 1.0, 200), rippleSoftMat);
  rippleSoft.rotation.x = -Math.PI / 2;
  rippleSoft.position.y = 0.01;
  scene.add(rippleSoft);

  /* ---------- 后处理：Bloom → 色彩输出 → 色散/暗角/颗粒 ---------- */
  const composer = new EffectComposer(renderer);
  composer.setPixelRatio(DPR);
  composer.setSize(window.innerWidth, window.innerHeight);
  composer.addPass(new RenderPass(scene, camera));

  const bloom = new UnrealBloomPass(new THREE.Vector2(window.innerWidth, window.innerHeight), 0.42, 0.52, 0.34);
  composer.addPass(bloom);
  composer.addPass(new OutputPass());

  const FinalShader = {
    uniforms: {
      tDiffuse: { value: null },
      uTime: { value: 0 },
      uRes: { value: new THREE.Vector2(1, 1) },
      uGrain: { value: 0.01 },
    },
    vertexShader: `
      varying vec2 vUv;
      void main(){
        vUv = uv;
        gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
      }`,
    fragmentShader: `
      uniform sampler2D tDiffuse;
      uniform float uTime;
      uniform vec2 uRes;
      uniform float uGrain;
      varying vec2 vUv;

      float hash(vec2 p){
        p = fract(p * vec2(123.34, 456.21));
        p += dot(p, p + 45.32);
        return fract(p.x * p.y);
      }
      void main(){
        vec2 uv = vUv;
        vec2 c = uv - 0.5;
        float r2 = dot(c, c);
        vec2 off = c * r2 * 0.007;
        vec3 col;
        col.r = texture2D(tDiffuse, uv + off).r;
        col.g = texture2D(tDiffuse, uv).g;
        col.b = texture2D(tDiffuse, uv - off).b;
        col *= 1.0 - smoothstep(0.14, 0.68, r2) * 0.44;
        col = mix(col, col * vec3(0.975, 0.985, 1.035), 0.5);
        float g = hash(uv * uRes + fract(uTime * 0.6) * 311.0) - 0.5;
        col += g * uGrain;
        gl_FragColor = vec4(col, 1.0);
      }`,
  };
  const finalPass = new ShaderPass(FinalShader);
  composer.addPass(finalPass);

  /* ---------- 视角与交互状态 ---------- */
  const S = {
    radius: 27,
    phi: 0.96,
    theta: -0.5,
    tx: -0.8,
    ty: -0.35,
    tRadius: 13.6,
    tPhi: 1.14,
    tTheta: 0.02,
    tTx: 0,
    tTy: 0.05,
    zoom: 1,
    tZoom: 1,
    mx: 0,
    my: 0,
    tmx: 0,
    tmy: 0,
    spin: 0.032,
    wave: 0,
    autoT: 0,
    intro: 0,
    introT: 0,
    introDur: 3.2,
  };

  function applyView() {
    if (isNarrow) {
      S.tRadius = 18.5;
      S.tPhi = 1.18;
      S.tTheta = 0.0;
      S.tTx = 0;
      S.tTy = 0;
    } else {
      S.tRadius = 13.6;
      S.tPhi = 1.14;
      S.tTheta = 0.02;
      S.tTx = 0;
      S.tTy = 0.05;
    }
  }
  applyView();

  function echo(force) {
    if (S.wave < 0 || force) {
      S.wave = 0;
      S.autoT = 0;
    }
  }

  function updateProj() {
    galaxyMat.uniforms.uProj.value =
      (window.innerHeight * DPR * 0.5) / Math.tan(THREE.MathUtils.degToRad(camera.fov * 0.5));
  }

  function resize() {
    const w = window.innerWidth;
    const h = window.innerHeight;
    camera.aspect = w / h;
    camera.updateProjectionMatrix();
    renderer.setPixelRatio(DPR);
    renderer.setSize(w, h);
    composer.setPixelRatio(DPR);
    composer.setSize(w, h);
    bgMat.uniforms.uAspect.value = w / h;
    starMat.uniforms.uDpr.value = DPR;
    finalPass.uniforms.uRes.value.set(w * DPR, h * DPR);
    updateProj();
  }

  window.addEventListener(
    'resize',
    () => {
      const nw = NARROW_Q.matches;
      if (nw !== isNarrow) {
        isNarrow = nw;
        applyView();
      }
      resize();
    },
    { passive: true },
  );

  window.addEventListener(
    'pointermove',
    (e) => {
      S.tmx = (e.clientX / Math.max(1, window.innerWidth) - 0.5) * 2;
      S.tmy = (e.clientY / Math.max(1, window.innerHeight) - 0.5) * 2;
    },
    { passive: true },
  );
  window.addEventListener('pointerleave', () => {
    S.tmx = 0;
    S.tmy = 0;
  });
  let downX = 0;
  let downY = 0;
  let downOk = false;
  window.addEventListener('pointerdown', (e) => {
    if (e.button !== 0 || (e.target && e.target.closest('a, button, input, textarea, select'))) {
      downOk = false;
      return;
    }
    downX = e.clientX;
    downY = e.clientY;
    downOk = true;
  });
  window.addEventListener('pointerup', (e) => {
    if (!downOk) return;
    downOk = false;
    if (e.target && e.target.closest('a, button, input, textarea, select')) return;
    if (Math.hypot(e.clientX - downX, e.clientY - downY) >= 6) return;
    echo(true);
  });
  window.addEventListener('pointercancel', () => {
    downOk = false;
  });

  /* 滚动时平滑加深背景暗罩，避免与下方卡片冲突 */
  let scrollQueued = false;
  function updateScrollVeil() {
    scrollQueued = false;
    if (!shade) return;
    const p = clamp(window.scrollY / Math.max(360, window.innerHeight * 0.72), 0, 1);
    shade.style.setProperty('--aether-scroll', p.toFixed(3));
  }
  window.addEventListener(
    'scroll',
    () => {
      if (!scrollQueued) {
        scrollQueued = true;
        requestAnimationFrame(updateScrollVeil);
      }
    },
    { passive: true },
  );
  updateScrollVeil();

  /* ---------- 动画循环 ---------- */
  const clock = new THREE.Clock();
  let tabVisible = !document.hidden;
  let rafId = 0;
  let spin = 0;
  let perfAcc = 0;
  let perfCount = 0;
  let degradeCount = 0;

  function renderFrame(dt, t) {
    const k = 1 - Math.exp(-dt * 2.4);
    S.radius = lerp(S.radius, S.tRadius * S.zoom, 1 - Math.exp(-dt * 2.6));
    S.phi = lerp(S.phi, S.tPhi, k);
    S.theta = lerp(S.theta, S.tTheta, k);
    S.tx = lerp(S.tx, S.tTx, k);
    S.ty = lerp(S.ty, S.tTy, k);
    S.zoom = lerp(S.zoom, S.tZoom, 1 - Math.exp(-dt * 3.5));
    S.mx = lerp(S.mx, S.tmx, 1 - Math.exp(-dt * 3.0));
    S.my = lerp(S.my, S.tmy, 1 - Math.exp(-dt * 3.0));

    const theta = S.theta + S.mx * 0.16;
    const phi = clamp(S.phi + S.my * 0.075, 0.35, 1.5);
    const r = S.radius;
    camera.position.set(
      S.tx + r * Math.sin(phi) * Math.sin(theta),
      S.ty + r * Math.cos(phi),
      r * Math.sin(phi) * Math.cos(theta),
    );
    camera.lookAt(S.tx, S.ty, 0);

    S.introT = Math.min(S.introT + dt, S.introDur);
    const it = clamp(S.introT / S.introDur, 0, 1);
    S.intro = 1 - Math.pow(1 - it, 3);
    galaxyMat.uniforms.uIntro.value = S.intro;

    spin += dt * S.spin;
    galaxy.rotation.y = spin;
    rings.rotation.y = -spin * 0.35;

    S.autoT += dt;
    if (S.autoT > 9.5) {
      S.autoT = 0;
      if (S.wave < 0) S.wave = 0;
    }
    if (S.wave >= 0) {
      S.wave += dt / 2.9;
      if (S.wave >= 1) {
        S.wave = -1;
        galaxyMat.uniforms.uPulse.value = 0;
        rippleMat.opacity = 0;
        rippleSoftMat.opacity = 0;
      } else {
        const w = S.wave;
        const wr = 0.4 + w * 16.0;
        galaxyMat.uniforms.uPulseR.value = wr;
        galaxyMat.uniforms.uPulse.value = Math.pow(Math.sin(Math.PI * Math.min(w * 1.04, 1)), 0.7);
        ripple.scale.setScalar(wr);
        rippleSoft.scale.setScalar(wr);
        rippleMat.opacity = Math.pow(1 - w, 1.6) * 0.58;
        rippleSoftMat.opacity = Math.pow(1 - w, 2.2) * 0.18;
      }
    }

    bgMat.uniforms.uTime.value = t;
    bgMat.uniforms.uMouse.value.set(S.mx, -S.my);
    starMat.uniforms.uTime.value = t;
    galaxyMat.uniforms.uTime.value = t;
    finalPass.uniforms.uTime.value = t;

    const beat = 1 + 0.05 * Math.sin(t * 1.7) + 0.025 * Math.sin(t * 3.1);
    coreHalo.scale.setScalar(3.3 * beat);
    coreHalo.material.opacity = 0.32 + 0.05 * Math.sin(t * 1.3);
    coreHot.scale.setScalar(0.95 * (1 + 0.08 * Math.sin(t * 2.3 + 1.0)));
    for (let i = 0; i < sparks.length; i++) {
      const sp = sparks[i];
      const u = sp.userData;
      sp.scale.setScalar(u.base * (0.85 + 0.25 * Math.sin(t * 1.4 + u.ph)));
    }
    for (let i = 0; i < sats.length; i++) {
      const s = sats[i];
      const a = s.angle0 + t * s.speed;
      s.sp.position.set(Math.cos(a) * s.radius, Math.sin(a) * s.radius, 0);
    }

    composer.render();
  }

  function loop() {
    rafId = 0;
    if (!tabVisible) return;
    rafId = requestAnimationFrame(loop);
    const dt = Math.min(clock.getDelta(), 0.05);
    const t = clock.elapsedTime;
    renderFrame(dt, t);

    if (t > 3 && degradeCount < 2) {
      perfAcc += dt;
      perfCount++;
      if (perfCount >= 100) {
        if (perfAcc / perfCount > 0.031 && DPR > 1) {
          DPR = Math.max(1, DPR * 0.72);
          resize();
          degradeCount++;
        }
        perfAcc = 0;
        perfCount = 0;
      }
    }
  }

  function syncRun() {
    if (tabVisible) {
      if (!rafId) {
        clock.getDelta();
        rafId = requestAnimationFrame(loop);
      }
    } else if (rafId) {
      cancelAnimationFrame(rafId);
      rafId = 0;
    }
  }

  document.addEventListener('visibilitychange', () => {
    tabVisible = !document.hidden;
    syncRun();
  });

  resize();
  renderFrame(0.016, 0.016);
  syncRun();
  setTimeout(() => echo(true), 120);
  document.body.classList.add('has-aether');
  document.documentElement.classList.remove('aether-pending');
})();
