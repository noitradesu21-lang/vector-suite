# ATK / VXE HID protocol

Status: **framing and command ids recovered from the vendor tool; no device captured yet.**
Read-only probe implemented (`vector probe`). Writes stay closed until a capture
proves the field semantics on real firmware.

## Provenance

Everything here comes from ATK V HUB 2.3.75, the vendor tool for this hardware
family:

```
atk-v-device-2.3.75.exe            NSIS installer
└── $PLUGINSDIR/app-64.7z          payload
    └── resources/app.asar         Electron bundle (122 MB)
        ├── dist/index-*.js        renderer: HID client, command enums, config map
        └── dist-electron/threads/HidDevice.worker.js   node-hid / usb backend
```

Command ids are quoted from enum initialisers such as `A[A.getMouseDpiConfig=25]`;
offsets from the config enum `A[A.maxDpi=2]`. No vendor code is copied, only the
numbers and their names.

## Framing

| offset | size | meaning |
|---|---|---|
| 0 | 2 | request code, `u16` little endian, 1..=65535, unique per transfer |
| 2 | 1 | command id |
| 3 | 1 | result code (`1` = success in the vendor tool's enum) |
| 4 | 60 | payload |

- Reports are **64 bytes**, sent as **report id 0** (`device.sendReport(0, buffer)`).
- A reply echoes the request code; the client matches on it and ignores everything else.
- A reply whose request code is **0** is an unsolicited device→host notice
  (`onDeviceToHostReportReceived`), never an answer.
- The vendor tool allocates request codes from a counter that wraps at 65535 and
  never uses 0.

## Command dialects

Two id spaces appear in the bundle. Which one a given firmware answers is
unknown until probed, so `vector probe` tries both.

### Mouse dialect (`dist/index-*.js`, "get…" ids)

| id | name | id | name |
|---|---|---|---|
| 18 | dataReporting | 25 | getMouseDpiConfig |
| 19 | getMouseInfo | 26 | setMouseDpiConfig |
| 20 | getSleepStatus | 27 | startPairing |
| 21 | getButtonInfo | 29 | getShortcutKey |
| 22 | setButtonInfo | 31 | getMacro |
| 23 | getMouseConfig | 33 | toggleCurrentConfig |
| 24 | setMouseConfig | 34 | toggleCurrentDpi |

### OEM dialect (reads are `set_id + 0x80`)

| id | name | id | name |
|---|---|---|---|
| 32 | SetReportRate | 160 | GetReportRate (implied) |
| 37 | SetDpiConfig | 165 | GetDpiConfig |
| 38 | SetDpiValue | 166 | GetDpiValue |
| 40 | SetSensorLift | 168 | GetSensorLift |
| 43 | SetMotionLessSleepTime | 171 | GetMotionLessSleepTime |
| 44 | SetKeyDebounce | 172 | GetKeyDebounce |
| — | — | 128 | GetFirmwareVersion |
| — | — | 129 | GetMouseInfo |
| — | — | 130 | GetConfigData |

## Config blob (DPI / rate / lift)

Offsets inside the config payload, each value followed by its own CRC byte:

| offset | field | note |
|---|---|---|
| 0 | reportRate | enum below |
| 1 | reportRateCRC | |
| 2 | maxDpi | `u16` LE |
| 4 | currentDpi | `u16` LE |
| 10 | silentHeight | LOD step |
| 12, 20, 28, 36 | dpi1, dpi3, dpi5, dpi7 stages | `u16` LE, 8 bytes apart |
| 44, 52, 60, 68 | per-stage colours | RGB |
| 76 | dpiRGBLightingEffects | |
| 78 | brightness | |
| 80 | speed | |
| 82 | enable | |
| 84-86 | articleLampR/G/B | |
| 88 | articleLampEffects | |

Report-rate enum: `wired1K=0`, `dongle1K=1`, `dongle2K=4`, `5=dongle4K`,
`6=dongle8K`, `9=wired8K`, plus a second table where `2=dongle8K`/`3=wired`.

## Still unknown (blocks writes)

1. CRC algorithm for the per-field CRC bytes.
2. Whether a config read is one 60-byte payload or chunked across several commands.
3. Result-code space beyond `1 = success`.
4. Timing requirements under 8 kHz polling, and behaviour while the vendor tool is open.
5. Bootloader path (`startUpgrade = 239`) — deliberately out of scope.

## Policy enforced in code

`vector probe` only sends ids from `Dialect::read_only_commands()`, and a unit
test fails if a setter ever appears in that list. Nothing in this repository
writes to a device yet.
