import json
import sys


def send(message):
    sys.stdout.write(json.dumps(message) + "\n")
    sys.stdout.flush()


def read():
    line = sys.stdin.readline()
    if not line:
        return None
    return json.loads(line)


initialize = read()
if initialize is None:
    sys.exit(1)
send({
    "jsonrpc": "2.0",
    "id": initialize["id"],
    "result": {
        "protocol": 1,
        "plugin": {"id": "dev.test.e2e", "version": "0.1.0"},
    },
})

initialized = read()
if initialized is None:
    sys.exit(1)

send({
    "jsonrpc": "2.0",
    "id": 2,
    "method": "ui/registerCommand",
    "params": {
        "id": "dev.test.e2e.run",
        "title": "Run E2E",
        "category": "Test",
    },
})
registered = read()
if registered is None:
    sys.exit(1)

send({
    "jsonrpc": "2.0",
    "id": 3,
    "method": "listener/start",
    "params": {
        "bind": "127.0.0.1:0",
        "wire": "cooked",
        "maxConnections": 1,
    },
})
started = read()
if started is None:
    sys.exit(1)

while read() is not None:
    pass
