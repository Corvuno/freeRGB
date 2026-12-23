// All website copy in one place. Rules: docs/website/REDESIGN_NOTES.md §5.
// Only state what is on main. Untested hardware is labelled "beta / not hardware-tested".
// Never use: safe, certified, tested for board X, protects your hardware, guaranteed.

export const repo = "https://github.com/leotrax3d/freeRGB"
export const blob = (path: string) => `${repo}/blob/main/${path}`

export const nav = [
  { href: "download/", label: "Download" },
  { href: "devices/", label: "Devices" },
  { href: "docs/", label: "Docs" },
  { href: "privacy/", label: "Privacy" },
] as const

// Legal notice and privacy policy of the site operator (shared with leotrax3d.dev for now).
export const legal = {
  imprint: "https://leotrax3d.dev/impressum.html",
  privacy: "https://leotrax3d.dev/datenschutzerklaerung.html",
}

export const hero = {
  badge: "Public beta · Windows and Linux",
  title: "One app for your RGB lighting and fans",
  lead:
    "freeRGB runs lighting effects across devices from different vendors and sets fan curves from your temperature sensors. It is open source, runs on your PC and needs no account.",
  primaryWindows: "Download for Windows",
  primaryLinux: "Install on Linux",
  note: "Beta for testing only, at your own risk. Most devices have not been tested on real hardware.",
  shotNote: "Simulated devices.",
  screenshotAlt:
    "The freeRGB lighting view: a preview of the devices above a grid of effects, with speed and cycle controls on the right.",
}

export const trust = [
  { title: "MIT or Apache-2.0", text: "Core source on GitHub. Modules ported from OpenRGB are GPL-2.0-or-later." },
  { title: "Runs locally", text: "No account. Online features stay off until you turn them on." },
  { title: "Windows and Linux", text: "Setup for Windows 10 and 11. .deb and AppImage for Linux." },
  { title: "No tracking by default", text: "No analytics or crash reporting. Download counting and ratings are opt-in." },
]

export const deviceTeaser = {
  title: "Check your hardware first",
  text: "Search by product name or USB ID. Each result shows whether the device works with the app today or needs a hardware module that you download in the app. All support is beta.",
  placeholder: "e.g. K70, Aura, 1b1c:1bfd",
  cta: "Open the device list",
}

export type Feature = {
  id: string
  eyebrow: string
  title: string
  text: string
  points: string[]
  screenshot: "lighting" | "layout" | "cooling" | "monitoring" | "profiles" | "macros" | "devices" | "marketplace" | "settings"
  alt: string
  maturity?: string
}

export const features: Feature[] = [
  {
    id: "devices",
    eyebrow: "Devices",
    title: "All your devices in one place",
    text: "Arrange keyboards, fans and strips as they sit on your desk, and a wave moves across the whole setup. Single devices or zones can run their own effect.",
    points: [
      "Rotate, mirror and save layouts",
      "Network lights: WLED, LIFX, Yeelight, E1.31 and DDP",
      "Graphics cards and RAM only through a running OpenRGB (off by default)",
    ],
    screenshot: "devices",
    alt: "Devices view listing simulated devices.",
  },
  {
    id: "cooling",
    eyebrow: "Cooling",
    title: "Fan curves from the sensors you choose",
    text: "Pick a temperature source, draw a curve and assign it to a fan or pump. Normal settings keep a minimum fan output and request full speed when a temperature is missing or critical. Unrestricted settings can bypass these limits.",
    points: ["Straight or rounded curves", "Import settings from FanControl", "You confirm every fan channel"],
    screenshot: "cooling",
    alt: "Cooling view with fan curves.",
  },
  {
    id: "monitoring",
    eyebrow: "Monitoring",
    title: "Temperatures and fan speeds over time",
    text: "Watch sensor history, set warning thresholds and export a diagnostic report with personal data removed.",
    points: ["Warning thresholds", "Custom sensors", "Redacted diagnostic export"],
    screenshot: "monitoring",
    alt: "Monitoring view with temperature and fan speed charts.",
  },
  {
    id: "automation",
    eyebrow: "Effects and profiles",
    title: "31 effects, profiles and macros",
    text: "Effects work offline. Some react to sound, the screen or temperatures, and that data stays on your PC.",
    points: ["Per-app profiles and shortcuts (off by default)", "Sound and screen effects", "Macro editor"],
    screenshot: "profiles",
    alt: "Profiles view listing saved lighting profiles.",
  },
]

export const platform = {
  title: "Built to be extended",
  text: "Other tools can read state and send commands through a local JSON-RPC API over a Windows named pipe or a Unix socket. By default no network port is opened.",
  points: [
    { title: "Local API", text: "JSON-RPC over named pipe or Unix socket." },
    { title: "Hardware modules", text: "Most device support comes as signed modules that you download in the app." },
    { title: "Effect plugins", text: "Effects run as sandboxed WebAssembly." },
  ],
}

export const platforms = [
  {
    id: "windows",
    title: "Windows 10 and 11",
    text: "64-bit Setup. It installs for all users, so Windows asks for administrator approval once. No browser runtime is needed.",
  },
  {
    id: "linux",
    title: "Linux",
    text: ".deb and AppImage for Ubuntu 24.04, Debian 13 or newer. Linux hardware support has not been tested.",
  },
] as const

export const faq = [
  {
    q: "Do I need to uninstall my vendor RGB software?",
    a: "Close it before you use freeRGB with real hardware. Two programs writing to the same device will fight over it. freeRGB detects common conflicts and leaves an affected device alone. The Windows installer can list installed vendor tools and start their uninstallers, but only if you select them.",
  },
  {
    q: "Why does Windows show a SmartScreen warning?",
    a: "The installer has no Authenticode certificate yet, so Windows does not know the publisher. Check the SHA-256 checksum first (see the download page). If it matches, choose More info, then Run anyway.",
  },
  {
    q: "Will it work with my hardware?",
    a: "Search the device list. Only a few devices are built into the app. Most need a hardware module, which you download in the app. Support was mostly implemented from protocol documentation and checked with simulated tests, so treat every device as beta.",
  },
  {
    q: "Can it control RAM and graphics card lighting?",
    a: "Not on its own. freeRGB has no drivers for them. It can drive them through a running OpenRGB, which is off by default.",
  },
  {
    q: "Can wrong fan settings damage my PC?",
    a: "Yes. freeRGB can lower fan and pump speeds, and low speeds can overheat components. Keep the minimum output and the critical-temperature fallback on and watch temperatures after every change. Motherboard fan control has not been confirmed on real hardware for most boards.",
  },
  {
    q: "Does freeRGB send any data?",
    a: "Not by default. You do not need an account. Community ratings and download counting are separate options that start switched off. Update checks and effect or module downloads from GitHub happen only when you start them.",
  },
  {
    q: "What does freeRGB cost?",
    a: "Nothing. It is a private, non-commercial open-source project. There is no paid tier.",
  },
  {
    q: "Does it work on Linux?",
    a: "There are .deb and AppImage packages. They are built and tested automatically, but Linux hardware support has not been tested.",
  },
  {
    q: "Where do I start when something breaks?",
    a: "The troubleshooting section of the user guide covers missing devices, connection errors and lighting that stays on after closing.",
  },
]

export const download = {
  title: "Download freeRGB",
  lead: "Public beta for Windows and Linux.",
  betaTitle: "For testing only, at your own risk.",
  betaText:
    "This beta can change lighting and lower fan and pump speeds, and faults can damage hardware.",
  betaLink: "Cooling limits",
  noRelease:
    "No published release was found when this page was built. You can still build freeRGB from source.",
}

export const devicesPage = {
  title: "Supported devices",
  lead:
    "Search the devices freeRGB knows about. Only a few are built into the app. Most need a hardware module, which you download in the app.",
  searchLabel: "Search devices",
  placeholder: "Product name, vendor or USB ID (vid:pid)",
  empty: "No device matches your search. Try fewer words or the USB ID from Device Manager.",
  // Owner rule (docs/legal/SAFETY_LIABILITY_TEXTS.md, D9): until hardware acceptance is done,
  // no text may say a specific device or board is confirmed. Verified and implemented share one label.
  statusLabels: {
    supported: "Built in · beta",
    module: "Module · download in the app",
    unpublished: "Module · not published yet",
    blocked: "Blocked",
    missing: "Not supported yet",
  },
  statusHelp: {
    supported: "Part of the app. Hardware confirmation is still open for every device.",
    module: "A hardware module you download in the app. Tested in simulation only.",
    unpublished: "Written as a hardware module, but not checked and published yet.",
    blocked: "Not usable yet: a transport is missing (for example SMBus) or the module still has a known defect.",
    missing: "Known from OpenRGB but not ported to freeRGB yet.",
  },
  fansTitle: "Fan controller chips",
  fansLead:
    "Motherboard fan control on Windows works through the board's Super I/O chip. The checks so far are simulated; hardware confirmation is still open for every chip.",
  fanStatus: {
    "hardware-verified": "Beta · not hardware-confirmed",
    simulated: "Beta · not hardware-confirmed",
    unsupported: "Read-only / not supported",
  } as Record<string, string>,
  note: "Supported in software does not mean confirmed on your hardware. Report what works and what does not on GitHub.",
}

export const docsPage = {
  title: "User guide",
  lead: "How to install freeRGB, set up lighting and fans, and fix common problems.",
  source: "This guide is docs/USER_GUIDE.md from the repository.",
  more: "More documentation on GitHub",
}

export const privacyPage = {
  title: "Privacy and legal",
  lead: "What this website does with your data, and where to find the project's legal texts.",
  sections: [
    {
      title: "This website",
      body: [
        "This site sets no cookies and runs no analytics or tracking. Fonts, scripts and images are served from this site. Your browser sends no requests to other services while you read these pages.",
        "Release data, download links and checksums are fetched from GitHub when the site is built, not when you visit. Links to GitHub only contact GitHub when you click them.",
        "If you switch between light and dark mode, the choice is saved in your browser's local storage. It never leaves your device.",
        "The site is hosted on GitHub Pages. GitHub receives your IP address and request data when it serves these pages; see GitHub's privacy statement.",
      ],
    },
    {
      title: "The freeRGB app",
      body: [
        "The app works offline and does not need an account. Community ratings and download counting start switched off, and the app contacts GitHub for updates, effects or modules only when you ask it to.",
        "The full privacy notice for the app is still a draft under legal review. You can read the current draft on GitHub.",
      ],
    },
    {
      title: "Licences",
      body: [
        "The freeRGB core is available under the MIT licence or the Apache License 2.0, at your choice. Hardware modules have their own licences; modules ported from OpenRGB are GPL-2.0-or-later. Third-party components and their licences are listed in THIRD_PARTY_NOTICES.md.",
        "This website uses the Inter typeface (SIL Open Font License 1.1) and Lucide icons (ISC licence).",
      ],
    },
    {
      title: "No affiliation",
      body: [
        "freeRGB is a private, non-commercial project. It is not affiliated with, endorsed by or sponsored by any hardware vendor or other RGB software project. Product names are used only to identify compatible hardware.",
      ],
    },
  ],
  links: [
    { label: "Privacy notice for the app (draft)", path: "docs/PRIVACY.md" },
    { label: "Licence (MIT)", path: "LICENSE-MIT" },
    { label: "Licence (Apache-2.0)", path: "LICENSE-APACHE" },
    { label: "Third-party notices", path: "THIRD_PARTY_NOTICES.md" },
    { label: "Security notes", path: "docs/SECURITY.md" },
  ],
}

export const footer = {
  line: "freeRGB is a private, non-commercial open-source project, provided without warranty.",
  affiliation: "Not affiliated with any hardware vendor or RGB software project.",
}
