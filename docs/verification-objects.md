# Verification objects (schema revision 50)

A verification is a durable record of explicit checks run against a trusted workspace. It is not a
receipt and does not change a receipt's verdict; it is evidence about *what ran now*.

## Object

```json
{
  "id": "ver-…",
  "workspace": "ws-…",
  "created_at": "…",
  "finished_at": "…",
  "verdict": "passed | failed | unstable | not_run",
  "paths": [{"path": "src/lib.rs", "before_digest": "…", "after_digest": "…", "state": "unchanged"}],
  "checks": [{"id": "test", "argv": ["cargo", "test"], "status": "passed", "exit_code": 0, "…": "…"}],
  "receipt": "rcpt_…",
  "limitations": ["a passing check proves only that the recorded argv exited successfully at this time"]
}
```

- Checks are argv (`POST /v1/verifications`); no shell is used. Up to 8 checks, each with a 900 s
  default timeout and a 3,600 s cap. Output is capped, hashed and tailed.
- Covered paths (up to 200) are hashed before and after the checks; the verdict is `unstable` when
  any covered path moved during the run. `not_run` means no checks were supplied.
- The object is stored under `<data>/verifications/<id>.json` and survives a restart.

## Receipts

`POST /v1/verifications/{id}/attach` links an object to an existing receipt. The link lives in the
verification object, not in the receipt's signed bytes; `GET /v1/receipts/{id}` returns it as
`linked_verifications`. The receipt's verdict and seal are untouched. Attaching to an unknown
receipt is `receipt_not_found`; malformed requests are `verification_invalid`.

## UI

Source control → **Verify** lists the current Git changed paths, runs editable checks, shows exit
codes/durations/output tails and path states, and can attach the result to a receipt. The surface
always repeats that a pass is not proof of correctness.
