#!/usr/bin/env bash
set -euo pipefail
receiver=${1:-l76k}
silicon=${2:-rev1}
case "$receiver" in l76k) protocol=0;; ubx) protocol=1;; *) echo 'Receiver must be l76k or ubx' >&2; exit 2;; esac
case "$silicon" in rev1|rev3) ;; *) echo 'Silicon must be rev1 (0.x/1.x) or rev3 (3.x)' >&2; exit 2;; esac
: "${IDF_PATH:?Activate ESP-IDF v6.1.1 with its export.sh first}"
project_root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
sdk_version=$(idf.py --version | sed -nE 's/^ESP-IDF v?([0-9]+\.[0-9]+(\.[0-9]+)?)([- ].*)?$/\1/p')
if [[ -z "$sdk_version" ]]; then
    echo 'Could not determine the active ESP-IDF release' >&2
    exit 2
fi
build_dir="$project_root/build-p4-$receiver-$silicon-idf$sdk_version"
broadcast=0
gpsdo=0
loopback=0
steer=0
fast_map=0
for option in "${@:3}"; do
    case "$option" in
        --ntp-broadcast) broadcast=1 ;;
        --gpsdo) gpsdo=1 ;;
        --pps-loopback) loopback=1 ;;
        --emac-steer) loopback=1; steer=1 ;;
        --fast-map) loopback=1; steer=1; fast_map=1 ;;
        *) echo "Unknown build option: $option" >&2; exit 2 ;;
    esac
done
if ((broadcast)); then build_dir="$build_dir-broadcast"; fi
if ((gpsdo)); then build_dir="$build_dir-gpsdo"; fi
if ((loopback)); then
    if [[ "$silicon" != rev3 ]] || ((gpsdo)); then
        echo 'PPS loopback requires rev3 and uses the GPSDO pin' >&2
        exit 2
    fi
    build_dir="$build_dir-pps-loopback"
fi
if ((steer)); then build_dir="$build_dir-steer"; fi
if ((fast_map)); then
    if [[ "$sdk_version" != 6.1.1 ]]; then
        echo 'Fast mapping is validated for ESP-IDF 6.1.1' >&2
        exit 2
    fi
    build_dir="$build_dir-fast-map"
fi
mkdir -p "$build_dir"
# Required on existing build trees as well: SDK defaults do not override a
# cached disabled value. Flash erase/OTA confirmation must not mask UART RX.
python3 - "$build_dir/sdkconfig.hwntp" "$silicon" <<'PY'
from pathlib import Path
import sys
p = Path(sys.argv[1])
if p.exists():
    required = {"CONFIG_UART_ISR_IN_IRAM", "CONFIG_ETH_TRANSMIT_MUTEX",
                "CONFIG_PCNT_ISR_IRAM_SAFE", "CONFIG_PCNT_CTRL_FUNC_IN_IRAM"}
    replace = set(required)
    if sys.argv[2] == "rev3":
        required.update({"CONFIG_SPIRAM", "CONFIG_SPIRAM_USE_CAPS_ALLOC",
                         "CONFIG_SPIRAM_SPEED_80M", "CONFIG_SPIRAM_IGNORE_NOTFOUND"})
        replace.update(required | {"CONFIG_SPIRAM_USE_MEMMAP", "CONFIG_SPIRAM_USE_MALLOC",
                                   "CONFIG_SPIRAM_SPEED_20M", "CONFIG_SPIRAM_SPEED_200M",
                                   "CONFIG_SPIRAM_SPEED_250M"})
    lines = [line for line in p.read_text().splitlines()
             if not any(line.startswith(key + "=") or line == "# " + key + " is not set" for key in replace)]
    p.write_text("\n".join(lines + [key + "=y" for key in sorted(required)]) + "\n")
PY
idf.py -C "$project_root/esp32_p4_ntp" -B "$build_dir" \
    -DIDF_TARGET=esp32p4 -DP4_PPS_LOOPBACK="$loopback" -DP4_EMAC_STEER="$steer" -DP4_FAST_MAP="$fast_map" -DP4_GPSDO="$gpsdo" -DP4_NTP_BROADCAST="$broadcast" -DP4_GNSS_UBX="$protocol" -DSDKCONFIG="$build_dir/sdkconfig.hwntp" \
    "-DSDKCONFIG_DEFAULTS=$project_root/esp32_p4_ntp/sdkconfig.defaults;$project_root/esp32_p4_ntp/sdkconfig.$silicon" build
python "$project_root/esp32_p4_ntp/tools/package.py" "$build_dir"
