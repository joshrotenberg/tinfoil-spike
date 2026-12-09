#!/bin/bash
# Assemble ordinary releases and run both bundled service launchers.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --workspace --release --locked
(cd examples/mix_service && MIX_ENV=prod mix release --overwrite)
(cd examples/rebar_service && rebar3 as prod release)
tool="$PWD/target/release/tinfoil"
mix_release="$PWD/examples/mix_service/_build/prod/rel/mix_service"
relx_release="$PWD/examples/rebar_service/_build/prod/rel/rebar_service"
openssl_prefix=${TINFOIL_OPENSSL_PREFIX:-$(brew --prefix openssl@4)}
work=$(mktemp -d /private/tmp/tinfoil-service.XXXXXXXX)
trap 'rm -r "$work"' EXIT
mkdir -p dist "$work/run here"
"$tool" pack --service mix "$mix_release" -o dist/mix_service
"$tool" pack --service relx --allow "$openssl_prefix" "$relx_release" -o dist/rebar_service

# Verify the hook under a different release directory name and catch a missing
# hook in either launcher. Keep the input release intact.
"$tool" native repair "$relx_release" --allow "$openssl_prefix" -o "$work/repaired"
"$tool" native verify "$work/repaired"
versioned_name=rebar_service-0.1.0
cp "$relx_release/bin/$versioned_name" "$work/repaired/bin/$versioned_name"
if "$tool" native verify "$work/repaired" >"$work/error" 2>&1; then
  echo "verification accepted a missing Relx OpenSSL hook" >&2
  exit 1
fi
grep -Fq "missing OpenSSL environment hook in bin/$versioned_name" "$work/error"

# Generate a test certificate and key outside the bundle.
cat > "$work/certificate.cnf" <<'CONF'
[req]
distinguished_name = dn
x509_extensions = ext
prompt = no
[dn]
CN = localhost
[ext]
subjectAltName = DNS:localhost
CONF
/usr/bin/openssl req -x509 -newkey rsa:2048 -nodes -days 1 \
  -config "$work/certificate.cnf" -out "$work/certificate.pem" -keyout "$work/key.pem" \
  >"$work/certificate.log" 2>&1

profile='(version 1) (allow default)
  (deny file-read* (subpath "/opt/homebrew") (subpath "/usr/local"))'
canary="$openssl_prefix/LICENSE.txt"
/bin/cat "$canary" >/dev/null
if /usr/bin/sandbox-exec -p "$profile" /bin/cat "$canary" >"$work/error" 2>&1; then
  echo "sandbox allowed Homebrew reads" >&2
  exit 1
fi
grep -Fq 'Operation not permitted' "$work/error"
for bundle in mix_service rebar_service; do
  codesign --verify --strict "dist/$bundle"
  cp "dist/$bundle" "$work/run here/$bundle executable"
done
"$tool" inspect dist/mix_service | grep -Fx 'protocol=mix-start'
"$tool" inspect dist/rebar_service | grep -Fx 'protocol=relx-foreground'
if "$tool" pack --service mix --entry Demo.CLI "$mix_release" -o "$work/conflict" 2>"$work/error"; then
  echo "service mode accepted a CLI entry point" >&2
  exit 1
fi
grep -Fq 'cannot be used with' "$work/error"
if "$work/run here/mix_service executable" stop >"$work/error" 2>&1; then
  echo "service bundle accepted an unexpected launcher argument" >&2
  exit 1
fi
grep -Fq 'service bundles take no arguments' "$work/error"

# Relx starts a distributed node. Give the fixture its own loopback EPMD port
# and terminate the test-owned EPMD process when finished.
/usr/bin/python3 - "$work" "$relx_release" "$profile" <<'PY'
from http.client import HTTPSConnection
import os
from pathlib import Path
import socket
import ssl
import subprocess
import sys
import time

work = Path(sys.argv[1])
relx_release = Path(sys.argv[2])
sandbox = ["/usr/bin/sandbox-exec", "-p", sys.argv[3]]
epmd_path = next(relx_release.glob("erts-*/bin/epmd"))
with socket.socket() as listener:
    listener.bind(("127.0.0.1", 0))
    port = listener.getsockname()[1]

runtime = work / "run here"
isolated = {"PATH": "/usr/bin:/bin:/usr/sbin:/sbin"}
certificate = work / "certificate.pem"
tls = ssl.create_default_context(cafile=str(certificate))


def check_https(port, message, pid, cache):
    conn = HTTPSConnection("localhost", port, timeout=5, context=tls)
    try:
        conn.request("GET", "/")
        response = conn.getresponse()
        assert response.status == 200
        assert response.read().decode() == f"hello from Erlang TLS: {message}\n"
    finally:
        conn.close()
    mappings = subprocess.check_output(["/usr/sbin/lsof", "-nP", "-Fn", "-p", str(pid)], text=True)
    paths = {Path(line[1:]) for line in mappings.splitlines() if line.startswith("n/")}
    assert not any(str(p).startswith(("/opt/homebrew/", "/usr/local/")) for p in paths)
    crypto = [p for p in paths if p.match("libcrypto*.dylib")]
    assert len(crypto) == 1 and crypto[0].name in {"libcrypto.3.dylib", "libcrypto.4.dylib"}
    for lib in ("beam.smp", "crypto.so", crypto[0].name, "legacy.dylib"):
        found = [p for p in paths if p.name == lib]
        assert len(found) == 1 and cache in found[0].parents, (lib, found)


with subprocess.Popen(
    [str(epmd_path), "-address", "127.0.0.1", "-port", str(port)],
    env=isolated,
    stdout=subprocess.DEVNULL,
    stderr=subprocess.DEVNULL,
) as epmd:
    try:
        for _ in range(100):
            with socket.socket() as probe:
                if probe.connect_ex(("127.0.0.1", port)) == 0:
                    break
            if epmd.poll() is not None:
                raise RuntimeError("fixture EPMD failed to start")
            time.sleep(0.02)
        else:
            raise RuntimeError("fixture EPMD did not become ready")

        for name, kind in [("mix_service", "mix"), ("rebar_service", "relx")]:
            home = work / (name + "-home")
            home.mkdir()
            live = work / (name + "-runtime")
            live.mkdir()
            cache = work / (name + "-cache")
            env = {
                **isolated,
                "HOME": str(home),
                "TINFOIL_CACHE_DIR": str(cache),
                "ERL_AFLAGS": "-start_epmd false",
                "ERL_EPMD_PORT": str(port),
                "RELEASE_DISTRIBUTION": "none",
                "RELX_OUT_FILE_PATH": str(live),
                "TINFOIL_TEST_CERT": str(certificate),
                "TINFOIL_TEST_KEY": str(work / "key.pem"),
            }
            for state in ("cold", "warm"):
                message = state + " runtime config"
                log_path = work / (name + ".log")
                with log_path.open("w") as log:
                    with subprocess.Popen(
                        sandbox + [str(runtime / (name + " executable"))],
                        cwd=runtime,
                        env={**env, "TINFOIL_SERVICE_MESSAGE": message},
                        stdout=log,
                        stderr=subprocess.STDOUT,
                    ) as proc:
                        try:
                            prefix = f"{kind} ready {proc.pid} "
                            for _ in range(120):
                                output = log_path.read_text(errors="replace")
                                ready = next((line[len(prefix):] for line in output.splitlines()
                                              if line.startswith(prefix)), None)
                                if ready is not None and proc.poll() is None:
                                    break
                                if proc.poll() is not None:
                                    raise RuntimeError(f"{name} exited early: {output}")
                                time.sleep(0.1)
                            else:
                                raise RuntimeError(f"{name} did not become ready: {output}")
                            if kind == "relx":
                                tls_port, _, config_message = ready.partition(" ")
                                assert config_message == message, ready
                                check_https(int(tls_port), message, proc.pid, cache)
                                print(f"PASS {kind} {state} HTTPS and legacy provider from cache")
                            else:
                                assert ready == message, ready
                            proc.terminate()
                            if proc.wait(timeout=10) != 0:
                                raise RuntimeError(
                                    f"{name} did not stop cleanly: {log_path.read_text(errors='replace')}"
                                )
                        finally:
                            if proc.poll() is None:
                                proc.kill()
                        print(f"PASS {kind} {state} start, original PID, runtime config and SIGTERM")
    finally:
        epmd.terminate()
        try:
            epmd.wait(timeout=3)
        except subprocess.TimeoutExpired:
            epmd.kill()
PY
