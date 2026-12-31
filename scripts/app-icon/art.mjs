// Draws tTerm's logo and mascot as 1024 x 1024 SVG. The logo, a solid black
// crab whose body is a terminal window with its `>_` prompt cut out, on a pale
// tile, is the app icon. Smaller icons use simpler drawings because the
// details of the full one turn to noise on a taskbar. The tray icon is
// not drawn here: the app rasterises the logo crab
// in tterm-ui at runtime, frame by frame, so it can animate. The mascot, a
// hermit crab whose shell is a terminal window, is
// the large picture in the README, where its detail has room. The mascot is
// wrapped in a sticker filter that roughens the ink lines and adds the white
// border and drop shadow. The filter needs a Chromium-class renderer: resvg,
// which `tauri icon` uses for SVG input, smears the displacement into blobs.

const INK = "#1f1a33"
const AMBER = "#ffc23d"
const CORAL = "#ff7059"
const CREAM = "#fff4dc"
const SCREEN = "#2b2752"

const STICKER_FILTER = `
    <filter id="sticker" x="-20%" y="-20%" width="140%" height="140%" color-interpolation-filters="sRGB">
      <feTurbulence type="fractalNoise" baseFrequency="0.018" numOctaves="2" seed="3" result="noise"/>
      <feDisplacementMap in="SourceGraphic" in2="noise" scale="12" xChannelSelector="R" yChannelSelector="G" result="rough"/>
      <feMorphology in="rough" operator="dilate" radius="22" result="fat"/>
      <feFlood flood-color="#ffffff"/>
      <feComposite in2="fat" operator="in" result="border"/>
      <feOffset in="border" dy="16" result="drop"/>
      <feFlood flood-color="#0b0820" flood-opacity="0.35"/>
      <feComposite in2="drop" operator="in"/>
      <feGaussianBlur stdDeviation="10" result="shadow"/>
      <feMerge><feMergeNode in="shadow"/><feMergeNode in="border"/><feMergeNode in="rough"/></feMerge>
    </filter>`

/** The beach tile: a warm sky, a pale sun and a strip of sand. */
const BACKGROUND = `
  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="#ffd88a"/><stop offset="1" stop-color="#f0905a"/>
    </linearGradient>${STICKER_FILTER}
  </defs>
  <clipPath id="tile"><rect width="1024" height="1024" rx="228"/></clipPath>
  <g clip-path="url(#tile)">
    <rect width="1024" height="1024" fill="url(#bg)"/>
    <circle cx="830" cy="190" r="72" fill="#fff6d6" opacity="0.85"/>
    <path d="M0 860 Q260 800 512 850 T1024 830 V1024 H0 Z" fill="#f3d39b" opacity="0.9"/>
  </g>`

/** A `>_` prompt whose chevron is `size` wide, drawn from its top-left corner. */
function prompt(x, y, size, width) {
  return `
      <path d="M${x} ${y} L${x + size} ${y + size * 0.7} L${x} ${y + size * 1.4}" fill="none" stroke="${AMBER}" stroke-width="${width}"/>
      <path d="M${x + size * 1.5} ${y + size * 1.45} H${x + size * 2.7}" stroke="${AMBER}" stroke-width="${width}"/>`
}

function sticker(art, transform) {
  const placement = transform ? ` transform="${transform}"` : ""
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" width="1024" height="1024">${BACKGROUND}
  <g filter="url(#sticker)"${placement} stroke="${INK}" stroke-width="18" stroke-linecap="round" stroke-linejoin="round">${art}
  </g>
</svg>
`
}

function eye(cx, cy) {
  return `
    <circle cx="${cx}" cy="${cy}" r="50" fill="#ffffff"/>
    <circle cx="${cx + 13}" cy="${cy + 10}" r="21" fill="${INK}" stroke="none"/>
    <circle cx="${cx + 5}" cy="${cy}" r="7" fill="#ffffff" stroke="none"/>`
}

/** The mascot on its beach tile. */
export function mascotIcon() {
  const shell = `
    <g transform="rotate(-8 615 450)">
      <rect x="400" y="250" width="430" height="390" rx="50" fill="${CREAM}"/>
      <path d="M450 250 H780 A50 50 0 0 1 830 300 V340 H400 V300 A50 50 0 0 1 450 250 Z" fill="${AMBER}" stroke="none"/>
      <rect x="400" y="250" width="430" height="390" rx="50" fill="none"/>
      <path d="M400 340 H830"/>
      <circle cx="455" cy="295" r="13" fill="${INK}" stroke="none"/>
      <circle cx="497" cy="295" r="13" fill="${INK}" stroke="none"/>
      <circle cx="539" cy="295" r="13" fill="${INK}" stroke="none"/>
      <rect x="440" y="375" width="350" height="225" rx="24" fill="${SCREEN}" stroke-width="12"/>${prompt(530, 430, 58, 26)}
    </g>`
  // Eye stalks and legs come before the body so the body covers their roots.
  const crab = `
    <path d="M345 625 Q330 545 322 480" fill="none" stroke-width="22"/>
    <path d="M440 620 Q455 545 470 480" fill="none" stroke-width="22"/>
    <path d="M300 785 Q270 830 250 865" fill="none" stroke-width="20"/>
    <path d="M375 800 Q370 840 360 880" fill="none" stroke-width="20"/>
    <path d="M455 795 Q475 835 495 870" fill="none" stroke-width="20"/>
    <ellipse cx="395" cy="700" rx="175" ry="112" fill="${CORAL}"/>
    <path d="M360 708 Q395 738 430 708" fill="none" stroke-width="12"/>
    <ellipse cx="318" cy="700" rx="26" ry="14" fill="#ffb3a6" stroke="none"/>
    <ellipse cx="472" cy="700" rx="26" ry="14" fill="#ffb3a6" stroke="none"/>${eye(320, 455)}${eye(472, 455)}
    <path d="M262 690 C268 605 165 582 112 640 L182 680 L108 714 C140 790 258 778 262 690 Z" fill="${CORAL}"/>
    <path d="M545 765 C540 718 600 702 632 732 L595 756 L637 778 C615 820 550 812 545 765 Z" fill="${CORAL}"/>`
  return sticker(shell + crab, "translate(40 -30)")
}

/** The logo's pale tile and its black crab, the only two colours it has. */
const LOGO_TILE = "#f1f0ec"
const LOGO_INK = "#17181c"

/** The smallest size, in px, the full logo is drawn at; below it the small one is. */
const FULL_FROM = 48
/** The smallest size, in px, the small logo is drawn at; below it the tiny one is. */
const SMALL_FROM = 20

// Match the application icon directories in the hicolor theme.
export const LINUX_ICON_SIZES = [16, 22, 24, 32, 36, 48, 64, 72, 96, 128, 192, 256, 512]

// The macOS and Linux launchers share the same silhouette at full size.
const LAUNCHER_INSET = 100

/** A pie slice from `from` to `to` degrees, clockwise from three o'clock. */
function sector(cx, cy, r, from, to) {
  const point = (degrees) => {
    const angle = (degrees * Math.PI) / 180
    return `${(cx + r * Math.cos(angle)).toFixed(1)} ${(cy + r * Math.sin(angle)).toFixed(1)}`
  }
  const large = to - from > 180 ? 1 : 0
  return `M${cx} ${cy} L${point(from)} A${r} ${r} 0 ${large} 1 ${point(to)} Z`
}

/**
 * The full logo, from 48 px up: eye stalks with pupils, claws whose mouths
 * point up and out, two legs a side, and the prompt cut out of the body. The
 * right half mirrors the left. Like every drawing it paints its solid parts
 * in `ink` and the cut-outs over them in `hole`, for the mask in `crab`.
 */
function fullLogo(ink, hole) {
  const arm = `
    <path d="M372 604 L262 466" stroke-width="46"/>
    <path d="${sector(262, 466, 80, -73, 223)}" stroke="none"/>`
  const eye = (x, pupil) => `
    <path d="M${x} 440 V338" stroke-width="30"/>
    <circle cx="${x}" cy="318" r="44" stroke="none"/>
    <circle cx="${x + pupil}" cy="321" r="17" fill="${hole}" stroke="none"/>`
  return `
    <g fill="${ink}" stroke="${ink}" stroke-linecap="round">
      <path d="M384 712 L340 776 M436 724 L416 790 M640 712 L684 776 M588 724 L608 790" stroke-width="26"/>${eye(448, 9)}${eye(576, 9)}
      <g>${arm}</g>
      <g transform="translate(1024 0) scale(-1 1)">${arm}</g>
      <rect x="340" y="430" width="344" height="300" rx="88" stroke="none"/>
      <path d="M420 530 L480 582 L420 634 M516 634 H610" fill="none" stroke="${hole}" stroke-width="44" stroke-linejoin="round"/>
    </g>`
}

/**
 * The small logo, from 20 px to 47 px: no legs or pupils, which turn to noise
 * there, and thicker stalks, arms and prompt.
 */
function smallLogo(ink, hole) {
  return `
    <g fill="${ink}" stroke="${ink}" stroke-linecap="round">
      <path d="M440 440 V320 M584 440 V320" stroke-width="48"/>
      <circle cx="440" cy="300" r="60"/><circle cx="584" cy="300" r="60"/>
      <path d="M360 600 L236 446 M664 600 L788 446" stroke-width="70"/>
      <path d="${sector(236, 446, 104, -69, 219)}" stroke="none"/>
      <path d="${sector(788, 446, 104, -39, 249)}" stroke="none"/>
      <rect x="318" y="420" width="388" height="340" rx="100" stroke="none"/>
      <path d="M410 530 L482 590 L410 650 M524 650 H624" fill="none" stroke="${hole}" stroke-width="64" stroke-linejoin="round"/>
    </g>`
}

/**
 * The tiny logo, for 16 px: the eyes sit straight on the body and every edge
 * falls on the 16 px grid, 64 units a pixel, so nothing smears.
 */
function tinyLogo(ink, hole) {
  return `
    <g fill="${ink}">
      <circle cx="384" cy="352" r="96"/><circle cx="640" cy="352" r="96"/>
      <path d="${sector(240, 448, 128, -72, 212)}"/><path d="${sector(784, 448, 128, -32, 252)}"/>
      <rect x="320" y="384" width="384" height="448" rx="96"/>
      <path d="M384 576 L512 640 L384 704 Z M544 704 H672 V768 H544 Z" fill="${hole}"/>
    </g>`
}

// At small launcher sizes the full logo's eye stalks and legs shrink below a
// pixel. Draw in tile pixels so the pupils and prompt still have clear gaps.
function launcherLogo({ grid, eye, claw, arm, legs, body, prompt, stroke }) {
  function draw(ink, hole) {
    const [x, y, radius, pupil] = eye
    const [cx, cy, r] = claw
    const [left, top, height, corner] = body
    const side = `
      <path d="M${x} ${y} V${top + 1} ${legs}"/>
      <circle cx="${x}" cy="${y}" r="${radius}" stroke="none"/>
      <circle cx="${x}" cy="${y}" r="${pupil}" fill="${hole}" stroke="none"/>
      <path d="M${cx} ${cy} ${arm}" stroke-width="${stroke * 1.5}"/>
      <path d="${sector(cx, cy, r, -65, 215)}" stroke="none"/>`
    return `
    <g transform="scale(${1024 / grid})" fill="${ink}" stroke="${ink}" stroke-width="${stroke}" stroke-linecap="round">
      <g>${side}</g>
      <g transform="translate(${grid} 0) scale(-1 1)">${side}</g>
      <rect x="${left}" y="${top}" width="${grid - left * 2}" height="${height}" rx="${corner}" stroke="none"/>
      <path d="${prompt}" fill="none" stroke="${hole}" stroke-width="${stroke * 1.25}" stroke-linejoin="round"/>
    </g>`
  }
  return { draw, box: null }
}

// The Windows taskbar has little vertical room. A taller terminal and
// thicker strokes keep the prompt legible at small sizes.
function taskbarLogo(ink, hole) {
  return `
    <g fill="${ink}" stroke="${ink}" stroke-linecap="round">
      <path d="M416 448 V256 M608 448 V256" stroke-width="56"/>
      <circle cx="416" cy="232" r="72"/><circle cx="608" cy="232" r="72"/>
      <path d="M324 644 L184 420 M700 644 L840 420" stroke-width="80"/>
      <path d="${sector(184, 420, 120, -69, 219)}" stroke="none"/>
      <path d="${sector(840, 420, 120, -39, 249)}" stroke="none"/>
      <rect x="272" y="416" width="480" height="448" rx="112" stroke="none"/>
      <path d="M380 552 L476 636 L380 720 M544 720 H652" fill="none" stroke="${hole}" stroke-width="72" stroke-linejoin="round"/>
    </g>`
}

// At 16 px the terminal spans eight whole pixels and the claws leave one
// pixel of the pale tile on either side.
function tinyTaskbarLogo(ink, hole) {
  return `
    <g fill="${ink}">
      <circle cx="384" cy="288" r="112"/><circle cx="640" cy="288" r="112"/>
      <path d="${sector(192, 448, 128, -72, 212)}"/><path d="${sector(832, 448, 128, -32, 252)}"/>
      <rect x="256" y="384" width="512" height="512" rx="128"/>
      <path d="M320 512 L512 640 L320 768 Z M544 704 H704 V768 H544 Z" fill="${hole}"/>
    </g>`
}

/**
 * Every drawing with the box its ink covers, `[left, top, right, bottom]` in
 * drawing units, which `crab` scales to fill the tile. A null box means the
 * drawing already fits its tile.
 */
const DRAWINGS = {
  full: { draw: fullLogo, box: [182, 274, 842, 803] },
  small: { draw: smallLogo, box: [132, 240, 892, 760] },
  tiny: { draw: tinyLogo, box: null },
  launcher16: launcherLogo({
    grid: 14, eye: [4.5, 3.5, 1.45, 0.62], claw: [2, 6.75, 1.6], arm: "L4.5 8.5",
    legs: "M5 10 L3.5 12 M6 10 L5.5 12", body: [4, 6, 5, 1],
    prompt: "M5.4 7.5 L6.5 8.5 L5.4 9.5 M7.55 9.5 H8.5", stroke: 0.9,
  }),
  launcher22: launcherLogo({
    grid: 18, eye: [6.5, 4.5, 1.55, 0.65], claw: [3.5, 7.5, 2.1], arm: "L5.5 10.5",
    legs: "M6.5 13 L4.75 15.5 M7.75 13 L7.5 15.75", body: [5, 7, 7, 2],
    prompt: "M6.75 9.25 L8.25 10.5 L6.75 11.75 M9.75 11.5 H11.25", stroke: 1,
  }),
  launcher24: launcherLogo({
    grid: 20, eye: [7.5, 4.5, 1.7, 0.73], claw: [3.75, 8.5, 2.3], arm: "L6.25 11.5",
    legs: "M7 14.5 L5.5 16.5 M8.75 15 L8.5 17", body: [5.5, 8, 7, 2],
    prompt: "M7.5 10 L9.25 11.5 L7.5 13 M10.75 12.75 H12.5", stroke: 1.1,
  }),
  launcher32: launcherLogo({
    grid: 26, eye: [10.5, 6.5, 2, 0.87], claw: [5, 10.5, 2.75], arm: "L8 14.5",
    legs: "M9 18.5 L7.5 21 M11 19 L10.5 21.5", body: [7, 10, 9.5, 2.75],
    prompt: "M9.75 13 L11.75 14.75 L9.75 16.5 M13.75 16.5 H16.25", stroke: 1.3,
  }),
  taskbar: { draw: taskbarLogo, box: null },
  tinyTaskbar: { draw: tinyTaskbarLogo, box: null },
}

/** How wide, in units of the 1024-unit tile, the crab spans on it. */
const TILE_FILL = 840

/**
 * The crab of `drawing` in `ink`, placed by the SVG `transform` if one is
 * given.
 *
 * The drawing is used as a mask over a block of ink, so its cut-outs are
 * transparent rather than painted in the tile colour, and the crab works on
 * a tile and on a menu bar alike.
 */
function crab(drawing, ink, transform = "") {
  const placement = transform ? ` transform="${transform}"` : ""
  return `
  <mask id="crab" maskUnits="userSpaceOnUse" x="-1024" y="-1024" width="3072" height="3072">
    <g${placement}>${DRAWINGS[drawing].draw("#ffffff", "#000000")}
    </g>
  </mask>
  <rect x="-1024" y="-1024" width="3072" height="3072" fill="${ink}" mask="url(#crab)"/>`
}

/** The transform that centres `drawing` on the tile and scales it to span `fill` units. */
function fitTile(drawing, fill) {
  const box = DRAWINGS[drawing].box
  if (!box) return ""
  const [left, top, right, bottom] = box
  const scale = (fill / (right - left)).toFixed(4)
  return `translate(512 512) scale(${scale}) translate(${-(left + right) / 2} ${-(top + bottom) / 2})`
}

/** Which logo drawing an icon rendered at `size` px uses. */
export function logoDrawing(size) {
  if (size >= FULL_FROM) return "full"
  if (size >= SMALL_FROM) return "small"
  return "tiny"
}

/**
 * The logo `drawing` on its tile, `inset` px in from each edge of the 1024 px
 * canvas. A faint rim keeps the pale tile apart from a white background.
 */
function tiled(drawing, inset, fill = TILE_FILL) {
  const size = 1024 - 2 * inset
  const scale = (size / 1024).toFixed(4)
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" width="1024" height="1024">
  <g transform="translate(512 512) scale(${scale}) translate(-512 -512)">
    <rect width="1024" height="1024" rx="228" fill="${LOGO_TILE}"/>
    <rect x="3" y="3" width="1018" height="1018" rx="225" fill="none" stroke="#000000" stroke-opacity="0.08" stroke-width="6"/>${crab(drawing, LOGO_INK, fitTile(drawing, fill))}
  </g>
</svg>
`
}

/** The shared PNG and SVG artwork, with an edge-to-edge tile. */
export function appIcon(drawing = "full") {
  return tiled(drawing, 0)
}

/** The Windows executable's ICO frames keep the same side margins at every size. */
export function windowsIcon(drawing = "full") {
  if (drawing === "tiny") return tiled("tinyTaskbar", 0)
  if (drawing === "small") return tiled("taskbar", 0)
  return tiled(drawing, 0, 896)
}

/** The app icon for macOS, whose template leaves a 100 px margin around the tile. */
export function macIcon(drawing = "full") {
  return tiled(drawing, LAUNCHER_INSET)
}

/** Linux panels can show the launcher at 1× even when the icon is very small. */
export function linuxIcon(size) {
  if (size >= FULL_FROM) return macIcon("full")
  const base = [32, 24, 22].find((grid) => size >= grid) ?? 16
  // Snap the tile to whole pixels, leaving 14 px for the smallest crab.
  const inset = size === 16 ? 1 : Math.round((size * LAUNCHER_INSET) / 1024)
  return tiled(`launcher${base}`, (inset * 1024) / size)
}
