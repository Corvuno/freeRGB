# Decisions

1. **No SignalRGB plugin code is reused.** Its licence is unknown; only interface facts
   (command bytes, LED indices) are used, with their source documented.
2. **hidapi with native backends** (`windows-native`, `linux-native`) – no C dependency.
3. **Report lengths come from the report descriptor** (own parser), not hard-coded values.
4. **Property write allowlist** – only `mode` is writable; flash brightness is never written.
5. **Effects are pure functions of time** – deterministic tests.
6. **Local API = JSON-RPC 2.0 over named pipe / Unix socket**, line-delimited. No TCP
   port by default; readable with any language, easy to test without sockets.
7. **Render loop on a dedicated thread, API on tokio.** HID calls block; tokio is only
   used where async I/O helps (IPC).
8. **Engine behind one mutex** for now. Simple and correct; an API call waits at most
   one frame. Revisit if the GUI needs higher-rate state streaming.
9. **Plugin system (planned):** declarative device descriptions (TOML) for layouts and
   known protocol variants; complex protocols as out-of-process plugins talking to the
   API instead of Rust dylibs (no stable Rust ABI). See `PLUGIN_SYSTEM.md`.
10. **Project name freeRGB, repo language English.**
11. **FIFO HID admission (2026-10-19):** retain process-wide serialization but
    allocate tickets before waiting on a condition variable. A worker cannot
    reacquire ahead of already queued workers. Guards advance the queue on drop,
    including unwind. This prevents overtaking, not slow HID calls or OS scheduling
    delays; hardware throughput improvements require measurement. No new dependency.
12. **Process plugins use private versioned stdio, not the shared API for frames.**
    A startup manifest allowlist feeds normal device workers; the local API manages
    start/stop/status. This avoids Rust ABI compatibility and API session ownership
    complexity. Existing latest-frame slots and reconnect backoff are reused.
    Tokio process pipes bound both reads and writes; faulted children are terminated.
    Native plugin execution is explicit trust, not sandboxing. One hardware plugin
    excludes built-in adapters until a shared cross-process transport exists.
13. **Validate saved state as strictly as API input.** Corrupt or semantically invalid
    startup state falls back with a warning; invalid profiles fail without mutating
    current state. Layered effects validate every contained effect's parameters.
14. **Broad motherboard fan support like FanControl (2026-10-22, project owner).**
    freeRGB controls every fan header LibreHardwareMonitor can drive, not only
    chips with audited register readback, accepting lower assurance than the
    previous policy. Support is tiered: *verified* (register readback, today's
    Nuvoton separate-mode path), *LHM-supported* (behavioural safeguards:
    per-channel opt-in after a guided RPM-response test, runtime RPM plausibility
    and fail-safe return to firmware), *read-only*. Pumps and unidentified
    channels are never reduced. Plan: `COOLING_BROAD_SUPPORT_PLAN.md`.
15. **One cooling evaluator in the Rust daemon (2026-11-04).** Every controller
    type runs in `freergb-control` inside `freergbd`; boot-time operation is
    the same daemon started headless (`--cooling-service`) with an independent
    watchdog, not a second evaluator in the protected C# service. The C# service
    keeps the native boundary. Its `BackgroundCooling` simple-curve mirror stays
    only until the protected service can authorize boot channels for a
    service-launched daemon (owner review + hardware, prompt 07). Cooling
    profiles never contain electrical channel bindings. See `COOLING_SERVICE.md`.
16. **Host-owned platform identity (2026-11-06).** HID API 1 gains optional
    `platform` labels on identify/initialize with default SDK delegation, so
    shipped modules and older hosts keep working. Read-only Windows registry
    and Linux sysfs discovery stays in the host, cached once per process and
    injectable in simulations. Only bounded board vendor/name and system
    product labels cross the broker; no serials, UUIDs, firmware blobs or raw
    handles. Exact model gating remains a module responsibility and grants no
    hardware write authority. This enables future DMI-gated detection without
    adding family ports or claiming hardware acceptance. See
    [HARDWARE_MODULES.md](HARDWARE_MODULES.md#read-only-platform-identity-api-1-additive-extension).


17. **Read-only HID identity extension v1 (2026-11-06).** Keep the API-1 envelope
    and legacy startup unchanged; opt in through a signed, versioned package
    probe policy. Before initialization, broker only explicitly allowed serial/
    product strings and feature report IDs/maximum lengths through the same
    daemon-owned handle and global HID gate. Reject every probe write even if
    a child bypasses the SDK. Keep strings transient and out of diagnostics.
    Protocols needing output writes for identity (Logitech receiver HID++ name)
    remain outside this extension. Family ports are separate external work.
    See HARDWARE_MODULES.md, "Read-only identity probes".
18. **Host-driven HID module timing (2026-11-06).** Keep outer protocol v1
    compatible with old modules, and version an optional initialize-result
    timing extension independently. Device workers call maintenance even without
    frames; modules never spawn timer threads or receive device handles. Host
    intervals are 500 ms to 10 s, with no catch-up bursts. Brokered per-packet
    delays release the HID gate, consume the existing call/deadline budget,
    and are capped at 100 ms each / 1 s total per request. API 2 bus and API 3
    cooling scheduling remain unchanged. Simulated fixture tests establish the
    generic timing contract; external port authors own vendor packet and
    hardware acceptance. See HARDWARE_MODULES.md.
19. **Opt-in hardware effect modes (2026-11-06).** Keep HID API 1 and negotiate
    a separately versioned catalog in initialize output. Old modules retain the
    existing wire shape and default SDK hooks. Validate OpenRGB-compatible mode
    metadata and parameters in host and SDK; execute commands on the owning
    worker through the existing broker. Hardware animation suspends streamed
    frames until explicit direct mode. Saving is a separate confirmed operation;
    automatically persistent modes are refused. No selection persistence or
    reconnect replay. Original fixture and virtual-device tests only, no family
    ports or hardware acceptance. See HARDWARE_MODULES.md, hardware effect modes.
20. **OpenRGB as a device source (2026-12-22).** Optional client for the OpenRGB SDK,
    off by default and loopback only, written from the protocol description so the
    core stays MIT/Apache. OpenRGB owns every USB device it lists; freeRGB opens the
    rest only when the list is stable and every entry is identified. Modes that save
    automatically are never streamed. Protocol 5; version 6 follows later. Simulated
    server tests only, no hardware acceptance. See OPENRGB_CLIENT.md.
21. **No motherboard access on portable computers, guarded starts elsewhere
    (2026-12-22).** After a report of a laptop freezing on start, the protected
    service refuses laptops and unknown computer types, waits after boot and
    stops for good after one start that Windows did not survive; the daemon does
    so after two. Motherboard support is no longer preselected in Setup, because
    it installs a kernel driver. There is no override for laptops. See
    COOLING_SAFETY.md, "Never freeze the computer on every start".
22. **OpenRGB-compatible server (2026-12-22).** Programs written for OpenRGB can
    colour freeRGB's devices over the OpenRGB SDK protocol (version 5). This is the
    one TCP port besides the local API, which stays pipe or socket only: off by
    default, bound to 127.0.0.1, lighting only, one Direct mode per device. Colours
    stay until the user chooses an effect. freeRGB's own client is refused so it
    cannot loop. See OPENRGB_SERVER.md.
23. **Effects per device and zone (2026-12-22).** One main effect stays the
    default. Assignments are exceptions on top of it (zone, then device, then
    main effect), stored in the state and in profiles as an optional field, so
    old profiles load unchanged. Zones are LED groups chosen by the user or
    suggested from LED names, because drivers report no zones. An own effect
    fills its device or zone unless it is told to follow the canvas. Equal
    effects share one instance, and only the pixels that LEDs look at are
    computed, so many effects cost little more than one.
24. **Network LED strips (2026-12-22).** E1.31, DDP and WLED are built in, written from
    the protocol descriptions. Only local unicast IP addresses the user entered; no
    discovery or multicast. Local test receivers only, no hardware acceptance.
25. **Inputs for downloadable effects (2026-12-22).** Effect API 2 adds sound,
    screen and temperature snapshots without host functions: the guest exports one
    buffer per permission and the host fills it before each frame, so the rule "no
    imports" stays. Package metadata and exports must name the same inputs. The
    daemon refuses an installation until the client repeats the permissions, and a
    live reload cannot add any. Guests get band energies, a 64 x 36 picture and the
    hottest value per kind of hardware, never recordings, full screenshots or device
    names. API 1 packages are unchanged. See EFFECT_PLUGINS.md.
26. **The Linux app starts the service (2026-12-23).** Packages and the AppImage open the
    window directly, so the window starts `freergbd` when none answers; nothing enables a
    systemd unit. An AppImage starts itself again with `--daemon`, because its mount ends
    with the process that owns it. The daemon claims its API lock before it opens any
    hardware and exits with code 4 if another one holds it. Start at login is an XDG
    autostart entry, which works for every package and without systemd. The udev rules are
    offered with `pkexec` and only when a supported device is connected but closed. See
    INSTALL.md.
27. **Further HID interfaces of one device (2026-12-23).** Modules may reach more
    interfaces of the device they were assigned, and of no other. The signed package
    lists them, the daemon finds and opens them, and anything uncertain is refused,
    because VID and PID cannot tell two equal devices apart. This is module API 5
    instead of an optional field, so older versions refuse such modules rather than
    send every report to the wrong interface. Simulated tests only. See
    HARDWARE_MODULES.md, further interfaces of the same device.
28. **Motherboard fans preselected and visible (2026-12-23).** Supersedes "no longer
    preselected" in no. 21; its other protections stay. The owner decided that fans and
    sensors are a basic function, so Setup selects them on new desktop installations
    and installs PawnIO without its own window. The Cooling page lists every
    motherboard fan with its speed, and otherwise says why there is none and offers to
    set it up. Pairing a control with a speed of the same name is a display, not a
    confirmed mapping; pump and floor rules are unchanged. See SETUP_WIZARD.md.
29. **Fans get names first (2026-12-24).** Testers could not use the Cooling page. The
    owner decided that the first start asks for the name of every detected fan and that
    only named fans are shown for control. Added to that: "Don't control" is a valid
    answer, a header where nothing turns needs none, and a fan that freeRGB controls is
    never hidden. The ready-made curves stay at or above the 40 % floor. Names are the
    channel bindings, now also for Linux headers. On Windows, one permission covers all
    fans of a change; fans on unverified chips are tested once before. See
    SETUP_WIZARD.md.
30. **Choosing is enough (2026-12-24).** From a walk through the main tasks as a first-time
    user. Choosing an effect or loading a profile switches the light on. The GUI
    remembers, until its window closes, the settings per effect and the colour chosen
    last, and tiles preview exactly what a click gives. A pause by the user is shown as a
    button where the light is missing, not as a warning on every page. A profile can be
    saved next to the effect. Speed runs from 0 to 100 % with a separate switch for the
    direction; the stored values and the API are unchanged.
31. **Fans on the iCUE LINK hub are shown, not controlled (2026-12-25).** The hub gives its
    speeds only in software mode. Every switch makes the lights flicker for a moment, which
    the owner saw on the real hub, and holding software mode would leave fans and pump
    without the hub's own curves. So the service reads the hub once when the Cooling page
    or the setup is opened, at most once a minute, and the page calls the speeds a
    snapshot. Built into the service instead of a cooling plugin, because nobody should
    have to install something to see the fans. Live speeds, control and lighting come
    together, as they need a session that freeRGB holds and guards. See PROTOCOLS.md.
32. **Quiet mode (2026-12-23).** One press, one hour, no settings. The daemon caps
    what the curves ask for instead of switching to another curve, so every existing
    fail-safe stays in force, and a cap that is not renewed expires. It ends for good
    on the first doubt and is never saved. The Windows service takes part through a
    short lease without administrator consent, because it can only slow authorized
    fans down to their floor and checks floors, pumps and heat itself. See
    COOLING_SAFETY.md, "Quiet mode".
