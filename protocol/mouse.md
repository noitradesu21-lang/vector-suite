# IGNIX Xtreme — protocol notes

Status: **nothing verified**.

## Known

- Config transport: WebHID through an OEM shell (`controlhub.top` bundle); the
  device table is data (`vid_...`/`pid_...` strings parsed at runtime), so the
  protocol is OEM-wide rather than Vortex-specific.
- MCU: Nordic nRF54L15. **The L15 has no USBD block** (L-Series USB lives on
  LM20A/B), so 8000 Hz over the 2.4 GHz link implies an HS-USB dongle with its
  own firmware and its own PID. That dongle PID is still unknown (PRD R-3).
- Settings documented by the manual: DPI, 125–8000 Hz polling, LOD 0.7/1/2 mm,
  debounce, sleep timer, dongle LED semantics.

## Phase-0 capture checklist

1. Mouse PID vs dongle PID; which endpoint serves config in each mode.
2. Whether config lives on the mouse or is tunnelled/stored in the dongle.
3. Report framing and chunking for the (large) DPI/profile table.
4. Polling-rate setting semantics: does 8 kHz require the cable, the dongle, or both?
5. DPI ceiling actually accepted by firmware (42 000 is a marketing number).
6. Checksum and length field.

## What the code assumes today

`MOUSE_LAYOUT` is simulated: fw string, DPI u16, polling u16, LOD enum, debounce,
profile index, angle snap, CRC16 at `0x1e`. No real firmware is writable.
