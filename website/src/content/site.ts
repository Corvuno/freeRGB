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
    "Lighting for devices from different vendors and fan curves from your temperature sensors. Open source, no account.",
  primaryWindows: "Download for Windows",
  primaryLinux: "Install on Linux",
  noteTitle: "Beta: for testing only, at your own risk.",
  note: "Most devices have not been tested on real hardware.",
  shotNote: "Simulated devices. The screenshots show the look of the next version; beta.11 looks a little different.",
  screenshotAlt:
    "The freeRGB lighting view: a preview of the devices above a grid of effects, with speed and cycle controls on the right.",
}

export const trust = [
  { title: "MIT or Apache-2.0", text: "Modules ported from OpenRGB are GPL-2.0-or-later." },
  { title: "Runs locally", text: "Online features stay off until you turn them on." },
  { title: "Windows and Linux", text: "Setup for Windows, .deb and AppImage for Linux." },
  { title: "No tracking by default", text: "Download counting and ratings are opt-in." },
]

export const deviceTeaser = {
  title: "Check your hardware first",
  text: "See whether your device is on the list. All support is beta.",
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
    text: "Arrange them as they sit on your desk, and a wave moves across the whole setup.",
    points: [
      "Own effects for single devices or zones",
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
    text: "Normal settings keep a minimum speed and request full speed when a temperature is missing or critical. Unrestricted settings can bypass these limits.",
    points: ["Straight or rounded curves", "Import settings from FanControl", "You confirm every fan channel"],
    screenshot: "cooling",
    alt: "Cooling view listing simulated fans, each with its own choice of speed.",
  },
  {
    id: "monitoring",
    eyebrow: "Monitoring",
    title: "Temperatures and fan speeds over time",
    text: "See how your PC behaves and get a warning at the limits you set.",
    points: ["Warning thresholds", "Custom sensors", "Redacted diagnostic export"],
    screenshot: "monitoring",
    alt: "Monitoring view with temperature and fan speed charts.",
  },
  {
    id: "automation",
    eyebrow: "Effects and profiles",
    title: "31 effects, profiles and macros",
    text: "Some react to sound, the screen or temperatures. That data stays on your PC.",
    points: ["Per-app profiles and shortcuts (off by default)", "Sound and screen effects", "Macro editor"],
    screenshot: "profiles",
    alt: "Profiles view listing saved lighting profiles.",
  },
]

export const platform = {
  title: "Built to be extended",
  text: "Other programs can control freeRGB too. By default no network port is opened.",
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
    text: "64-bit Setup. Windows asks for administrator approval once.",
  },
  {
    id: "linux",
    title: "Linux",
    text: ".deb for Ubuntu 24.04, Debian 13 or newer. AppImage for Arch, CachyOS, Fedora and others. Not tested with real hardware.",
  },
] as const

export const faq = [
  {
    q: "Do I need to uninstall my vendor RGB software?",
    a: "No, but close it before you use freeRGB. Two programs writing to the same device will fight over it.",
  },
  {
    q: "Why does Windows show a SmartScreen warning?",
    a: "The installer is not signed yet, so Windows does not know the publisher. Check the file as shown on the download page, then choose More info and Run anyway.",
  },
  {
    q: "Will it work with my hardware?",
    a: "Search the device list. Most devices need a hardware module, which you download in the app. Support has mostly been checked in simulation, so treat every device as beta.",
  },
  {
    q: "Can it control RAM and graphics card lighting?",
    a: "Only through a running OpenRGB, which is off by default.",
  },
  {
    q: "Can wrong fan settings damage my PC?",
    a: "Yes. freeRGB can lower fan and pump speeds, and low speeds can overheat components. Keep the minimum output and the critical-temperature fallback on and watch temperatures after every change. Motherboard fan control has not been confirmed on real hardware for most boards.",
  },
  {
    q: "Does freeRGB send any data?",
    a: "Not by default. Ratings and download counting start switched off. Updates, effects and modules come from GitHub only when you ask for them.",
  },
  {
    q: "What does freeRGB cost?",
    a: "Nothing. There is no paid version.",
  },
  {
    q: "Does it work on Linux?",
    a: "There are .deb and AppImage packages with automated tests. Real devices have not been tested on Linux.",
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

/**
 * Install commands for Linux, shown on the Linux card of the download page. Add an entry only
 * once the command works for everyone, for example { label: "Arch, CachyOS", command: "…" }.
 */
export const linuxCommands: { label: string; command: string }[] = [
  {
    label: "Any distribution",
    command: "curl -fsSL https://raw.githubusercontent.com/leotrax3d/freeRGB/main/scripts/install-linux.sh | sh",
  },
]

export const devicesPage = {
  title: "Supported devices",
  lead:
    "Most devices need a hardware module, which you download in the app. All support is beta.",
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
