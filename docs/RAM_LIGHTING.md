# RAM lighting

freeRGB can light DDR5 sticks with an ENE controller (firmware `AUDA0-E6K5-0101`, such as
G.Skill Trident Z5 RGB) on AMD boards, on Windows.

```
freergbd (user) ── named pipe, text lines ── ram-service (Windows service, GPL)
                                                └ PawnIO (signed driver, installed by the user)
                                                    └ SMBus ── sticks
```

* `modules/ram-lights` is a workspace of its own and a separate program. PawnIO needs
  administrator rights; freeRGB does not get them. `crates/freergb-daemon/src/ram.rs` is the
  client and contains no register numbers.
* The lines are described in `modules/ram-lights/src/protocol.rs`. The pipe accepts local
  users only, and nothing that arrives there can name a register.
* `ram.get` reports the state. Without the helper it is `no_helper` and nothing else happens.

## Limits

The bus also carries each stick's startup data (SPD) and power chip. A damaged SPD can keep
a PC from starting, so `modules/ram-lights/src/bus.rs` lists everything that can be sent, and
the Windows part checks that list again before every exchange:

* Only addresses 0x70 to 0x77. Never 0x30-0x37, 0x48-0x4F or 0x50-0x57.
* Writes: colours in direct mode, direct mode on or off, apply. The controller's save command
  cannot be expressed.
* The lock shared by monitoring programs is held from choosing a register until it was used.
* The first error ends all traffic until freeRGB is restarted. Sticks that stop answering,
  as after sleep, are looked for again, at most five times in ten minutes. A helper that does not answer in time counts as an error.
* Nothing is sent while OpenRGB, SignalRGB, iCUE or ASUS Aura runs. The service looks every
  two seconds, freeRGB with every device search.

## Sticks that share an address

After a cold start all sticks can answer at 0x77 until a program gives each its own address.
The service does this only when it was installed with `--give-addresses`; the owner of the PC
has to agree first. Otherwise the state is `shared_address` and the sticks keep their own
effect.

## Installing

`ram-service.exe --install` asks for administrator rights once and copies itself to
`Program Files\freeRGB RAM`. freeRGB then starts the service when it runs, and the service
stops by itself 90 seconds after freeRGB has left. `--remove` undoes that. The log is
`log.txt` in the same folder.

## Status

Looking for the sticks was confirmed on one PC (ASUS ROG STRIX B650E-F, two Trident Z5 RGB
sticks at 0x71 and 0x73, eight lights each). Showing colours is tested with simulated sticks
only, not on hardware.
