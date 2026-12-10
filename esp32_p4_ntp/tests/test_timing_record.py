"""The host analyzer must not score gaps, reboots, or unqualified intervals."""
import contextlib
import importlib.util
import io
import json
from pathlib import Path
import tempfile
root=Path(__file__).resolve().parents[2]
spec=importlib.util.spec_from_file_location('timing_record',root/'esp32_p4_ntp/tools/timing_record.py')
module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module)
rows=[]
for sequence in (1,2,4,5):
    rows.append(dict(version='test',pps_sequence=sequence,pps_raw_edge_ns=sequence*10**9,
                     clock_state='LOCKED',pps_last_interval_ns=10**9,ab_period_ns=10**9-10,
                     ab_rate_ns_per_sec=5,pps_period_ns=10**9-2,learning_model_valid=True,
                     learning_prediction_ns=10**9-1,dashboard_load=False))
rows.append(dict(rows[-1],pps_sequence=6,pps_raw_edge_ns=10**9)) # reboot with deceptively consecutive sequence
rows.append(dict(rows[-1],pps_sequence=7,pps_raw_edge_ns=2*10**9,clock_state='ACQUIRING'))
rows.append({'error':'timeout'})
with tempfile.TemporaryDirectory(prefix='p4-timing-tool-') as folder:
    path=Path(folder)/'record.jsonl';path.write_text(''.join(json.dumps(row)+'\n' for row in rows))
    captured=io.StringIO()
    with contextlib.redirect_stdout(captured):module.analyze(path)
    result=json.loads(captured.getvalue())
    assert result['baseline']=={'samples':2,'rmse_ns':5.0}
    assert result['learned_model']=={'samples':2,'rmse_ns':1.0}
    assert result['served_period']=={'samples':2,'rmse_ns':2.0}
    assert result['gaps_or_restarts']==2 and result['http_failures']==1
    for row in rows[:4]:
        row.update(ab_period_ns=None, ab_rate_ns_per_sec=None, learning_model_valid=None,
                   frequency_period_ns=10**9-3, regression_ready=True)
    path.write_text(''.join(json.dumps(row)+'\n' for row in rows[:4]))
    captured=io.StringIO()
    with contextlib.redirect_stdout(captured):module.analyze(path)
    result=json.loads(captured.getvalue())
    assert result['regression']=={'samples':2,'rmse_ns':3.0}
    assert result['baseline']['samples']==0
print('P4 host timing recorder: causal scoring, gaps/reboots, qualification and request error accounting passed')
