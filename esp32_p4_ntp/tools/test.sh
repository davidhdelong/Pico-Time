#!/usr/bin/env bash
set -euo pipefail
project_root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
cd "$project_root"
test_dir=$(mktemp -d /tmp/p4-ntp-test.XXXXXX)
trap 'rm -rf "$test_dir"' EXIT
for mode in normal sanitized; do
    flags=()
    if [ "$mode" = sanitized ]; then flags=(-fsanitize=address,undefined,float-cast-overflow -fno-sanitize-recover=all); fi
    for source in esp32_p4_ntp/tests/test_ptp.c esp32_p4_ntp/tests/test_broadcast.c esp32_p4_ntp/tests/test_history.c esp32_p4_ntp/tests/test_phase.c esp32_p4_ntp/tests/test_adaptive.c esp32_p4_ntp/tests/test_stability.c esp32_p4_ntp/tests/test_precision.c esp32_p4_ntp/tests/test_learning.c esp32_p4_ntp/tests/test_diagnostics.c esp32_p4_ntp/tests/test_p4.c esp32_p4_ntp/tests/test_rtc.c esp32_p4_ntp/tests/test_update.c esp32_p4_ntp/tests/test_net_time.c; do
        cc -DRTC_32K_HOST_TEST=1 -DRTC_32KHZ_GPIO=2 -std=c11 -Wall -Wextra -Werror -I. -Iesp32_p4_ntp/main "${flags[@]}" \
        "$source" esp32_p4_ntp/main/p4_clock.c esp32_p4_ntp/main/p4_learning.c esp32_p4_ntp/main/p4_stability.c esp32_p4_ntp/main/p4_adaptive.c esp32_p4_ntp/main/p4_phase.c esp32_p4_ntp/main/p4_kalman.c esp32_p4_ntp/main/p4_history.c esp32_p4_ntp/main/p4_broadcast.c esp32_p4_ntp/main/gnss.c esp32_p4_ntp/main/p4_rtc.c esp32_p4_ntp/main/p4_update.c esp32_p4_ntp/main/p4_net_time.c esp32_p4_ntp/main/p4_ptp_core.c esp32_p4_ntp/main/p4_interleave.c rtc_32k.c \
        ubx.c rtc_holdover.c ntp_uncertainty.c -lm -o "$test_dir/test"
        "$test_dir/test"
    done
done
python3 esp32_p4_ntp/tests/test_status.py
python3 esp32_p4_ntp/tests/test_dashboard.py
python3 esp32_p4_ntp/tests/test_update_handler.py
python3 esp32_p4_ntp/tests/test_update_startup.py
python3 esp32_p4_ntp/tests/test_update_dashboard.py
python3 esp32_p4_ntp/tests/test_upload_tool.py
python3 esp32_p4_ntp/tests/test_hwntp_adapter.py
python3 esp32_p4_ntp/tests/test_ptp_adapter.py
python3 esp32_p4_ntp/tests/test_ptp_history.py

python3 esp32_p4_ntp/tests/test_counter_adapter.py

python3 esp32_p4_ntp/tests/test_capture_adapter.py
python3 esp32_p4_ntp/tests/test_timing_record.py
