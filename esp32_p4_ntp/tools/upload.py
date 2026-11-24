"""Upload an application image to an OTA-enabled P4 on a trusted local network.

The initial 0.3.0 installation requires USB; this command never sends a merged
factory image and never reads a key from the device's HTTP interface.
"""
import argparse
import getpass
import hashlib
import json
from pathlib import Path
import struct
import urllib.error
import urllib.parse
import urllib.request


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("url", help="Device base URL, e.g. http://10.254.0.152")
    parser.add_argument("image", type=Path, help="pico_time_p4.bin (application only)")
    parser.add_argument("--key-file", type=Path, help="Private file containing the update key")
    args = parser.parse_args()
    parsed = urllib.parse.urlsplit(args.url)
    if parsed.scheme != "http" or not parsed.hostname or parsed.username or parsed.password or parsed.query or parsed.fragment or parsed.path not in ("", "/"):
        parser.error("Use a plain http://host[:port] device URL on a trusted local network")
    endpoint = args.url.rstrip("/") + "/api/update"
    # Never forward the credential through a redirect, even to another LAN host.
    class NoRedirect(urllib.request.HTTPRedirectHandler):
        def redirect_request(self, req, fp, code, msg, headers, newurl):
            return None
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirect())
    with opener.open(endpoint, timeout=10) as response:
        info = json.load(response)
    if not info.get("enabled") or info.get("busy") or info.get("pending_verify"):
        raise SystemExit("Device is not ready for an update")
    data = args.image.read_bytes()
    if len(data) < 353 or len(data) > info["max_image_bytes"] or data[0] != 0xE9:
        raise SystemExit("Choose an application .bin within the device size limit")
    magic, schema, receiver, layout, reserved = struct.unpack_from("<16sIIII", data, 288)
    if (magic, schema, layout, reserved) != (b"PICO_TIME_P4_OTA", 1, 1, 0) or receiver not in (0, 1):
        raise SystemExit("Not a compatible P4 application image")
    if ("UBX" if receiver else "L76K") != info["receiver"]:
        raise SystemExit("Image uses the wrong GPS receiver variant")
    key = args.key_file.read_text().strip() if args.key_file else getpass.getpass("Update key: ")
    if len(key) != 64 or any(c not in "0123456789abcdef" for c in key):
        raise SystemExit("Update key must be 64 lowercase hexadecimal characters")
    print(f"Uploading {len(data):,} bytes for {info['receiver']}; SHA-256 {hashlib.sha256(data).hexdigest()}")
    request = urllib.request.Request(endpoint, data=data, method="POST",
                                     headers={"Content-Type": "application/octet-stream", "X-Update-Key": key})
    try:
        with opener.open(request, timeout=125) as response:
            result = json.load(response)
    except urllib.error.HTTPError as error:
        try:
            message = json.load(error).get("error", "Update rejected")
        except (ValueError, UnicodeDecodeError):
            message = "Update rejected"
        raise SystemExit(f"HTTP {error.code}: {message}") from None
    if not result.get("ok"):
        raise SystemExit("Unexpected response; check the dashboard before retrying")
    print("Image verified. Device is rebooting; check its version and update status in about 30 seconds.")


if __name__ == "__main__":
    main()
