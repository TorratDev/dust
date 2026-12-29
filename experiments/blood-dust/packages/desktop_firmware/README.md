# desktop_firmware

Blood DS BIOS/firmware file discovery, path resolution, validation and bounded loading for the
desktop frontend. All files are optional by default (the DS core can run on HLE BIOS and its
built-in default firmware); callers can require individual files with `FirmwareRequirements`.

## Files and sizes

| Kind | Standard name | Alias | Expected size |
| --- | --- | --- | --- |
| BIOS7 | `bios7.bin` | `nds7.bin` | 16 KiB (`16384` bytes) |
| BIOS9 | `bios9.bin` | `nds9.bin` | 16 KiB (`16384` bytes) |
| Firmware | `firmware.bin` | — | 256 KiB (`262144` bytes) |

Names are matched case-insensitively during discovery; the standard name wins over the `nds*`
alias when both exist. Only the standard Nintendo DS firmware size is accepted (DSi/iQue
variants are not handled here).

## Core integration note

Inspected `packages/ds` (dust_ds):

- BIOS7/BIOS9: `DsCore` only uses high-level BIOS emulation (`bios_hle.blood`); there is no
  public API to load external BIOS bytes.
- Firmware: `DsCore.from_bytes` constructs the SPI flash with `ds_firmware_default(model)`; no
  public `DsCore` method accepts external firmware bytes. `dust_ds.ds_spi_new_with_firmware` and
  `dust_ds.ds_flash_new` exist at the SPI/flash layer, and `DsCore.mem.spi` is public, but this
  module does not mutate core internals. `FirmwareSet` is therefore storage/validation ready for
  a future core loader; it exposes bytes, sizes, hashes and paths.

`FirmwareSet` hashes use `dust_common.fnv1a_*` (FNV-1a 64) because the std library has no SHA-256
in this toolchain version.

## Resolution precedence

`resolve_paths` is pure and resolves each file as:

1. explicit per-file path (`FirmwarePaths.bios7/bios9/firmware`) — `Explicit`
2. game override directory (`FirmwareConfig.game_dir`) — `Game`
3. global directory (`FirmwareConfig.dir`) — `Global`
4. default `firmware/` directory — `Default`

A higher layer replaces lower layers wholesale for that file. Paths are lexically normalized
and rejected if they are empty, contain `..` components, NUL bytes, or backslashes. Discovery
lists the chosen directory and matches case-insensitive standard/alias names.
