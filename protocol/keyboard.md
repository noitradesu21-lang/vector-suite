# ESSENTIAL75 HE — protocol notes

Status: **nothing verified**. This file records what the official driver exposes
and what still has to be captured before any write path is allowed.

## Known from `he.pressplayid.com/app.js`

| Item | Value |
|---|---|
| Transport | WebHID, usagePage `0xFF1B`, usage `0x91` |
| Filter | vendorId `0x2E3C`, productId `0xC366`, product string `ET75PADHEARGB` |
| Firmware features | calibration start/stop, rapid trigger, dead band, SOCD, per-key remap, macros, lighting, knob |
| Shared shell | same bundle serves Keycool/KZZI/Fantech/Wraith/Varo/Silvermonkey/NSYCA boards |

## Verified from `he.pressplayid.com/app.js` (2,068,303 bytes, fetched 2026-12-01)

- The page is a **multi-brand shell**, not a Press Play-only tool: 36 WebHID
  filters across five vendor ids — `0x0416`, `0x117F`, `0x17EF`, `0x2E3C`,
  `0x34D3` — with brand keys for Varo, Abko, Wraith, Qwerty, Essential,
  Hepressplay, Cidoo, Klassegear, KZZI, Fantech, Keycool, Machenike and more.
- **Every filter uses usage page `0xFF1B` (65307)**; usage is `1` or `0x91` (145).
- The target pair's keyboard is present: `0x2E3C:0xC366` with usage page
  `0xFF1B`, usage `0x91` — matching the PRD.
- Transport inside the page: a HID bridge exposing `sendReport(reportId, data)`
  plus `inputreport` events (WebHID when available, a native bridge otherwise).
  No feature-report path is used.
- Extracted table lives in `data/pressplay-device-db.json`; `vector models`
  prints it, and `vector devices` names the keyboard when it sees the PID.

## Command map recovered from `app.js`

Packet: 63 bytes, command id in byte 0, report id 0. Replies carry a status word
at bytes 2..3 and a payload length at byte 4 (data from byte 5). Several
commands use bytes 4/5 as a sub-selector and are matched on the echo of that
byte, so a reply is identified by `reply[0] == cmd` plus the selector echo.

| id | use | request bytes quoted from the driver |
|---|---|---|
| 1 | heartbeat | `[0]=1` |
| 9 | custom lighting value | `[0]=9` |
| 11 | enter bootloader | `[0]=11` |
| 13 | product string | `[0]=13` |
| 20 | sleep/standby timer, device settings | `[0]=20,[1]=2` for the getter |
| 21 | serial number | `[0]=21` |
| 23 | music rhythm state | `[0]=23` |
| 25 | custom lighting count | `[0]=25` |
| 33 | trigger config, poll rate, profile index | `[0]=33`, then `[4]=1,[5]=9` (poll rate) or `[4]=24,[5]=4` (trigger) |
| 35 | ADC on/off (key calibration streaming) | `[0]=35` |
| 36 | SOCD | `[0]=36` |
| 38 | dead band pages | `[0]=38,[1]=0`, 29 keys per page, page id at reply 2..3 |

Decoding that is implemented read-only today:

- **poll rate** — reply byte 6: `1→1000 Hz`, `2→2000`, `4→4000`, `8→8000`.
- **sleep timer** — big-endian `u16` at byte 8 (sleep) and byte 10 (standby), seconds.
- **trigger config** — quantum = `(reply[7] || 10) / 100` (or `/1000` on high-precision
  firmware), travel = `((reply[9] << 8) | reply[6]) * quantum`, actuation = `reply[10] * quantum`.
- **dead band** — 29 pairs (top, bottom) per page.

`vector kbprobe --read poll|sleep|trigger|deadband` performs exactly these.

### Per-key trigger record (read)

`readTriggerData` addresses one key at a time: `[0]=33,[4]=24,[5]=5`, row at
`[6] = index / 22`, column at `[7] = index % 22`. The reply decodes as:

| field | compact firmware (`appConfig.type == 1`) | extended firmware |
|---|---|---|
| mode | `reply[6]` | `reply[6]` |
| travel | `reply[7]` | `reply[11] << 8 \| reply[7]` |
| interval1 | `reply[9]` | `reply[13] << 8 \| reply[9]` |
| interval2 | `reply[10]` | `reply[14] << 8 \| reply[10]` |

`vector kbprobe --read key --key <index>` performs this for one key.

### Write paths — documented, deliberately not implemented

Recovered so the information exists, but no code sends them:

- **setTrigger** — 31-byte record placed at offset 5: `[0]=mode`, bytes 1..22 are
  a bitmap of which of the 22 columns share this record, `[23]=travel & 0xff`,
  `[24]` the same byte again, `[25]=interval1 & 0xff`, `[26]=interval2 & 0xff`,
  `[27]=travel >> 8`, `[28]` again, `[29]=interval1 >> 8`, `[30]=interval2 >> 8`.
- **resetTrigger** — `[0]=33,[4]=24,[5]=6`, no acknowledgement expected.
- **setDeadBand** — cmd 38, sub 1, page index big-endian at `[2..4]`, chunk length
  at `[4]`, data from `[5]`, 58 bytes per packet over a 264-byte map (132 keys ×
  2 bytes), ack matched on `reply[0]==38 && reply[1]==1`.

Why they are not wired: the travel/intervals are raw units whose scale depends on
firmware (`type`, `isHighPrecision`, `isTravelPrecision` flags), and a wrong
scale means an unusable actuation point with no documented reset. The read path
above is how that scale gets confirmed on real hardware first.

## Phase-0 capture checklist (blocks every write)

1. Report ID and payload length for a read (`GET_*`) and a write (`SET_*`).
2. Header layout: opcode offset, sequence/ack bytes, chunking of blobs > report size.
3. Config memory map: actuation table base, RT table base, SOCD, dead band, keymap,
   macro slots, lighting, slot count.
4. Length/checksum location and algorithm (CRC16? sum? none?).
5. Calibration preconditions and whether a config write invalidates calibration.
6. Firmware version string format and the safe way to refuse an unknown one.
7. Minimum inter-report delay; behaviour while 8 kHz polling is active.

## What the code assumes today

`KEYBOARD_LAYOUT` in `src/devices.rs` is a **simulation layout**, not the vendor's:
81 keys, 3 bytes per key (actuation u16 in 0.01 mm + RT u16 in 0.02 mm), scalars at
`0x08..0x0f`, CRC16-CCITT over `0..262`. It exists so the profile/rollback
machinery can be written and tested before hardware capture; `firmware_writable`
refuses every real firmware string, so the shipping PID cannot be written.
