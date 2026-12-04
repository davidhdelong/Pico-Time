"""Merge the exact IDF flash manifest into a factory image; never flashes."""
import hashlib
import json
import pathlib
import subprocess
import sys
import struct

folder = pathlib.Path(sys.argv[1]).resolve()
manifest = json.loads((folder / "flasher_args.json").read_text())
app = (folder / "pico_time_p4.bin").read_bytes()
config = json.loads((folder / "config/sdkconfig.json").read_text())
assert config.get("BOOTLOADER_APP_ROLLBACK_ENABLE"), "Rollback must be enabled"
assert config.get("ETH_TRANSMIT_MUTEX"), "Raw and IP-stack Ethernet transmissions must be serialized"
assert config.get("PCNT_ISR_IRAM_SAFE") and config.get("PCNT_CTRL_FUNC_IN_IRAM"), "32k counter reception must remain cache-safe"
assert config.get("UART_ISR_IN_IRAM"), "UART RX must remain active during flash operations"
assert config.get("ESPTOOLPY_FLASHSIZE") == "4MB"
magic, schema, receiver, layout, reserved = struct.unpack_from("<16sIIII", app, 288)
assert (magic, schema, layout, reserved) == (b"PICO_TIME_P4_OTA", 1, 1, 0)
assert receiver in (0, 1) and len(app) <= 0x1E0000
assert struct.unpack_from("<H", app, 12)[0] == 0x12 and app[23] == 1
expected = {"nvs": (1, 2, 0x9000, 0x6000), "phy_init": (1, 1, 0xF000, 0x1000),
            "otadata": (1, 0, 0x10000, 0x2000), "ota_0": (0, 0x10, 0x20000, 0x1E0000),
            "ota_1": (0, 0x11, 0x200000, 0x1E0000)}
partitions = {}
table = (folder / "partition_table/partition-table.bin").read_bytes()
for start in range(0, len(table), 32):
    entry = table[start:start+32]
    if entry[:2] != b"\xaa\x50":
        break
    _, kind, subtype, offset, size, name, _ = struct.unpack("<HBBII16sI", entry)
    partitions[name.rstrip(b"\0").decode()] = (kind, subtype, offset, size)
assert partitions == expected, "Unexpected OTA partition layout"
assert manifest["app"]["offset"] == "0x20000"
output = folder / "pico_time_p4.factory.bin"
args = [sys.executable, "-m", "esptool", "--chip", "esp32p4", "merge-bin", "-o", str(output)]
args += manifest["write_flash_args"]
for offset, name in sorted(manifest["flash_files"].items(), key=lambda pair: int(pair[0], 16)):
    args += [offset, str(folder / name)]
subprocess.run(args, check=True)
factory = output.read_bytes()
for offset, name in manifest["flash_files"].items():
    data = (folder / name).read_bytes()
    assert factory[int(offset, 16):int(offset, 16)+len(data)] == data
description = json.loads((folder / "project_description.json").read_text())
release = {"version": description["project_version"], "idf_version": description["git_revision"],
           "receiver": "UBX" if receiver else "L76K",
           "layout": layout, "min_chip_revision": struct.unpack_from("<H", app, 15)[0],
           "max_chip_revision": struct.unpack_from("<H", app, 17)[0], "app_offset": "0x20000",
           "max_image_bytes": 0x1E0000, "app_bytes": len(app),
           "app_sha256": hashlib.sha256(app).hexdigest(),
           "factory_sha256": hashlib.sha256(factory).hexdigest(), "rollback_enabled": True}
(folder / "pico_time_p4.release.json").write_text(json.dumps(release, indent=2)+"\n")
for name in ("pico_time_p4.bin", output.name):
    data = (folder / name).read_bytes()
    print(f"{name}: {len(data)} bytes; SHA-256 {hashlib.sha256(data).hexdigest()}")
