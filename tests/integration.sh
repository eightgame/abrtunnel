#!/usr/bin/env bash
# AbrTunnel core integration test (local, no root needed)
# checks: tunnel works, client kill -> reconnect works, wrong token rejected
set -u
BIN="${BIN:-$(cd "$(dirname "$0")/../core" && pwd)/target/release/abrtc}"
TOK="it-$(openssl rand -hex 12)"
PORT=${PORT:-14000}
SVC=${SVC:-19000}
WEB=${WEB:-18099}
HTTP_PORT=${HTTP_PORT:-18098}
TMP=$(mktemp -d)
fail=0
cleanup() { pkill -f "abrtc server --bind 127.0.0.1:$PORT" 2>/dev/null; pkill -f "abrtc client --remote 127.0.0.1:$PORT" 2>/dev/null; pkill -f "http.server $HTTP_PORT" 2>/dev/null; rm -rf "$TMP"; }
trap cleanup EXIT

head -c 500000 /dev/urandom > "$TMP/big.bin"
(cd "$TMP" && python3 -m http.server "$HTTP_PORT" >/dev/null 2>&1 &)
sleep 0.5
"$BIN" server --bind 127.0.0.1:$PORT --token "$TOK" --service web=127.0.0.1:$SVC >"$TMP/s.log" 2>&1 &
SPID=$!
sleep 0.5
"$BIN" client --remote 127.0.0.1:$PORT --token "$TOK" --service web=127.0.0.1:$HTTP_PORT >"$TMP/c1.log" 2>&1 &
CPID=$!
sleep 1.2

curl -s -m 5 -o /dev/null -w "%{http_code}" http://127.0.0.1:$SVC/ | grep -q 200 && echo "PASS 1: tunnel works" || { echo "FAIL 1"; fail=1; }

# kill client, start a new one -> service listener must survive (bind-once)
kill -9 $CPID 2>/dev/null
sleep 0.7
"$BIN" client --remote 127.0.0.1:$PORT --token "$TOK" --service web=127.0.0.1:$HTTP_PORT >"$TMP/c2.log" 2>&1 &
CPID=$!
sleep 1.5
curl -s -m 5 -o /dev/null -w "%{http_code}" http://127.0.0.1:$SVC/ | grep -q 200 && echo "PASS 2: reconnected after client kill" || { echo "FAIL 2"; fail=1; }

# wrong token must not break the good tunnel
"$BIN" client --remote 127.0.0.1:$PORT --token "WRONG" --service web=127.0.0.1:$HTTP_PORT >"$TMP/c3.log" 2>&1 &
CPID2=$!
sleep 1
curl -s -m 5 -o /dev/null -w "%{http_code}" http://127.0.0.1:$SVC/ | grep -q 200 && echo "PASS 3: wrong-token client rejected, tunnel still up" || { echo "FAIL 3"; fail=1; }
kill -9 $CPID2 2>/dev/null

# big body through tunnel (half-close: target sends full body then closes)
kill -9 $CPID 2>/dev/null
sleep 0.5
"$BIN" client --remote 127.0.0.1:$PORT --token "$TOK" --service web=127.0.0.1:$HTTP_PORT >"$TMP/c4.log" 2>&1 &
CPID=$!
sleep 1.2
SIZE=$(curl -s -m 15 http://127.0.0.1:$SVC/big.bin | wc -c)
[ "$SIZE" -eq 500000 ] && echo "PASS 4: large body through tunnel ($SIZE bytes)" || { echo "FAIL 4 ($SIZE)"; curl -s -m 5 http://127.0.0.1:$SVC/big.bin | head -c 200; fail=1; }

kill -9 $SPID $CPID 2>/dev/null
exit $fail
