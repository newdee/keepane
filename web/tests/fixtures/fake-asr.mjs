// A stand-in for CrispASR's server (`crispasr --server ... --port P`), for
// the voice tests: /health answers, /v1/audio/transcriptions says what it
// was sent ("heard 1.2 s in zh") and writes it down in requests.jsonl beside
// the model it was given, for the test to read (its expected values come
// from here, never from the page).
import fs from "node:fs";
import http from "node:http";
import path from "node:path";

const arg = (name) => process.argv[process.argv.indexOf(name) + 1];
const port = Number(arg("--port"));
// Written beside the model the test made (`-m`).
const here = path.dirname(arg("-m"));
const log = path.join(here, "requests.jsonl");
// For the test to end it (keepane keeps it ten idle minutes).
fs.writeFileSync(path.join(here, "fake-asr.pid"), String(process.pid));

/** The WAV inside a multipart body: its format and length. */
function wavOf(body) {
  const at = body.indexOf("RIFF");
  if (at < 0) return null;
  let i = at + 12;
  let fmt = null;
  while (i + 8 <= body.length) {
    const id = body.toString("latin1", i, i + 4);
    const size = body.readUInt32LE(i + 4);
    if (id === "fmt ") fmt = { channels: body.readUInt16LE(i + 10), rate: body.readUInt32LE(i + 12), bits: body.readUInt16LE(i + 22) };
    if (id === "data" && fmt) return { ...fmt, seconds: size / (fmt.rate * fmt.channels * (fmt.bits / 8)) };
    i += 8 + size + (size & 1);
  }
  return null;
}

const field = (body, name) => {
  const m = body.toString("latin1").match(new RegExp(`name="${name}"\\r\\n\\r\\n([^\\r]*)`));
  return m ? m[1] : null;
};

http
  .createServer((req, res) => {
    if (req.method === "GET" && req.url === "/health") return res.end('{"status":"ok"}');
    if (req.method !== "POST" || req.url !== "/v1/audio/transcriptions") {
      res.statusCode = 404;
      return res.end();
    }
    const parts = [];
    req.on("data", (c) => parts.push(c));
    req.on("end", () => {
      const body = Buffer.concat(parts);
      const wav = wavOf(body);
      const language = field(body, "language");
      fs.appendFileSync(log, JSON.stringify({ language, ...wav }) + "\n");
      res.setHeader("Content-Type", "application/json");
      res.end(JSON.stringify({ text: ` heard ${wav ? wav.seconds.toFixed(1) : "?"} s in ${language ?? "auto"} ` }));
    });
  })
  .listen(port, "127.0.0.1");
