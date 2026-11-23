// Execute the actual C dashboard script against a typed firmware snapshot.
const fs = require('fs');
const vm = require('vm');
const assert = require('assert');
const input = JSON.parse(fs.readFileSync(0, 'utf8'));
const elements = new Map();
for (const match of input.html.matchAll(/\bid=(?:"([^"]+)"|'([^']+)'|([^\s>]+))/g)) {
  let text = '-';
  const element = { className: '' };
  Object.defineProperty(element, 'textContent', {
    get: () => text, set: value => { text = String(value); }
  });
  elements.set(match[1] || match[2] || match[3], element);
}
const document = {
  hidden: false, body: { className: 'stale' },
  getElementById: id => elements.get(id),
  addEventListener: () => {}
};
let timer = 0;
const context = {
  document, Date, Number, Math, Error, AbortController,
  setTimeout: (_fn, delay) => { timer = delay; return 1; },
  clearTimeout: () => {},
  fetch: async url => {
    assert.strictEqual(url, '/api/health');
    if (input.offline) throw Error('simulated transport failure');
    return { ok: true, json: async () => input.health };
  }
};
const script = input.html.match(/<script>([\s\S]*)<\/script>/)[1];
(async () => {
  await vm.runInNewContext(script, context);
  const fields = Object.fromEntries([...elements].map(([key, value]) => [key, value.textContent]));
  if (input.offline) {
    assert.strictEqual(document.body.className, 'stale');
    assert(fields.status.startsWith('Device unavailable'));
    assert.strictEqual(timer, 4000);
  } else {
    assert.strictEqual(document.body.className, '', fields.status);
    assert.strictEqual(fields.freshness, 'Live snapshot');
    assert.strictEqual(timer, 2000);
    assert(!Object.values(fields).some(v => /undefined|NaN/.test(v)));
    assert(fields.status.includes(input.expect));
    assert(fields.version.includes('rust-test'));
    assert.strictEqual(fields.ip, '10.254.0.10');
    if (input.health.sntp_stratum === 1) {
      assert(fields.quality_total.endsWith(' us'));
      assert(fields.sqw === 'Qualified');
      assert.strictEqual(fields.tzname, 'America/Chicago');
      assert.strictEqual(fields.tzoffset, '-06:00');
      assert.strictEqual(fields.sats, input.ubx ? '18' : '12');
    }
  }
})().catch(error => { console.error(error); process.exitCode = 1; });
