/**
 * The receipt detail surface (phase B2; the old `ide-receipt-detail` and `ide-receipt-fail`
 * captures). Five sections in fixed order, then limitations, signature & attestation, attachments
 * and the re-check. Everything rendered is the engine's: this component composes view models and
 * never computes a verdict, a signature state or a coverage number itself.
 */
import type { JSX } from "react";
import { useState } from "react";
import {
  Button,
  Cell,
  Column,
  Dialog,
  DialogTrigger,
  Disclosure,
  DisclosurePanel,
  Heading,
  Modal,
  Row,
  Table,
  TableHeader,
  TableBody,
  Tooltip,
  TooltipTrigger,
} from "react-aria-components";

import type { CommandClient } from "../../lib/api/commands";
import {
  acceptedWord,
  attachmentLabel,
  contradictionSides,
  coverageLine,
  exportFormats,
  notVerifiedRows,
  notesHeadLabel,
  recheckDrifted,
  recheckLabel,
  signingLabel,
  statusOf,
  threeFacts,
  coverageShort,
  workflowCitationLine,
  workflowCitations,
} from "../../lib/receipts/view";
import type {
  DerivedVerdictView,
  ReceiptAttachmentView,
  ReceiptAttachmentsResponse,
  ReceiptDocumentView,
  ReceiptExportResponse,
  ReceiptKeysResponse,
  ReceiptSummary,
  ReceiptVerifyResponse,
} from "../../lib/receipts/types";
import { receiptDetail, receiptVerdict } from "../../lib/receipts/types";

interface Props {
  client: CommandClient;
  summary: ReceiptSummary | null;
  detail: ReceiptDocumentView | null;
  onReload: () => Promise<void>;
}

export function ReceiptDetail({ client, summary, detail, onReload }: Props): JSX.Element {
  const [message, setMessage] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [exported, setExported] = useState<ReceiptExportResponse | null>(null);
  const [keys, setKeys] = useState<ReceiptKeysResponse | null>(null);
  const [attachments, setAttachments] = useState<ReceiptAttachmentsResponse | null>(null);

  if (!detail || !summary) {
    return (
      <section className="cd-rcpt-detail cd-rcpt-empty" aria-label="Receipt detail">
        <p className="cd-muted">
          Select a receipt to see its claim, its evidence, its verdict, and the three separate facts
          that decide whether it is accepted.
        </p>
      </section>
    );
  }

  const fields = receiptDetail(detail);
  const verdict = receiptVerdict(detail);
  const status = statusOf(summary);
  const accepted = acceptedWord(detail);
  const rows = notVerifiedRows(detail);
  const sides = contradictionSides(detail);
  const workflowEvidence = workflowCitations(detail);
  const signing = detail.signing;
  const attachment: ReceiptAttachmentView = detail.attachments[0] ?? {
    attached: false,
    ref_name: "refs/notes/receipts",
    state: "none",
  };
  const recheck = summary.recheck
    ? {
        checked_at: summary.recheck.checked_at,
        root_available: summary.recheck.state !== "unavailable",
        current: summary.recheck.state === "current",
        commit_state: "present" as const,
        signature: signing,
        drift: { changed: [], added: [], removed: [] },
        reasons: [],
      }
    : undefined;

  async function run(action: () => Promise<void>): Promise<void> {
    setBusy(true);
    setError(null);
    setMessage(null);
    try {
      await action();
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="cd-rcpt-detail" aria-label="Receipt detail" data-receipt-id={fields.id}>
      <header className="cd-rcpt-detail-head">
        <h1 className="cd-rcpt-detail-title">
          <span className={`cd-rcpt-badge cd-rcpt-tone-${status.tone}`} data-tone={status.tone}>
            <span aria-hidden="true">{status.icon}</span> {accepted ?? status.word}
          </span>
          <span className="cd-rcpt-id">{fields.id}</span>
        </h1>
        <p className="cd-muted">
          {fields.claim.kind} · {fields.workspace.name} ·{" "}
          {fields.subject.commit ? `commit ${fields.subject.commit.slice(0, 8)}` : "worktree"} ·
          created {fields.created_at}
          {fields.sealed ? ` · sealed ${fields.sealed.sealed_at}` : " · not sealed"}
        </p>
        {detail.pre_v2 ? (
          <p className="cd-rcpt-note" role="note">
            This receipt was issued before the actionable verdict fields existed (receipt/1).
            Re-issue it to get not-run rows with what-would-verify and estimates.
          </p>
        ) : null}
        {accepted ? (
          <p className="cd-rcpt-accepted">
            Verified: every required check ran and passed with admissible evidence at or above its
            floor, and the re-check is current.
          </p>
        ) : (
          <p className="cd-muted">{detail.acceptance.detail}</p>
        )}
        <div className="cd-rcpt-actions" role="group" aria-label="Receipt actions">
          <Button
            className="cd-button"
            isDisabled={busy}
            onPress={() =>
              run(async () => {
                const verified: ReceiptVerifyResponse = await client.receiptVerify(fields.id);
                setMessage(
                  verified.matches_stored
                    ? `seal matches the derivation (${verified.derived_verdict_digest.slice(0, 12)}…)`
                    : "the stored verdict does not match the derivation; the export is blocked",
                );
                await onReload();
              })
            }
          >
            Verify seal
          </Button>
          <Button
            className="cd-button"
            isDisabled={busy}
            onPress={() =>
              run(async () => {
                const response = await client.receiptRecheck(fields.id);
                setMessage(recheckLabel(response.recheck));
                await onReload();
              })
            }
          >
            Re-check workspace
          </Button>
          <Button
            className="cd-button"
            isDisabled={busy}
            onPress={() =>
              run(async () => {
                const collected = await client.receiptCollect(fields.id, {});
                setMessage(
                  `collected ${collected.checks.length} check(s) · now ${collected.state}`,
                );
                await onReload();
              })
            }
          >
            Collect…
          </Button>
          <DialogTrigger>
            <Button className="cd-button">Export…</Button>
            <Modal className="cd-modal">
              <Dialog className="cd-dialog" aria-label="Export the receipt attestation">
                <Heading slot="title" className="cd-dialog-title">
                  Export the attestation
                </Heading>
                <ul className="cd-rcpt-export-list">
                  {exportFormats().map((format) => (
                    <li key={format.name}>
                      <strong>{format.name}</strong> — {format.detail}. Proves: {format.proves}.
                      Does not prove: {format.doesNot}.
                    </li>
                  ))}
                </ul>
                <div className="cd-dialog-actions">
                  <Button
                    className="cd-button"
                    onPress={() =>
                      run(async () => {
                        const response = await client.receiptExport(fields.id, {
                          recheck: false,
                        });
                        setExported(response);
                        setMessage(response.limitation);
                      })
                    }
                  >
                    Export (unsigned)
                  </Button>
                  <Button
                    className="cd-button"
                    onPress={() =>
                      run(async () => {
                        const store = await client.receiptKeys();
                        setKeys(store);
                        const trusted = store.keys.find((key) => key.trusted);
                        if (!trusted) {
                          setMessage("no trusted signing key; generate and trust one first");
                          return;
                        }
                        const response = await client.receiptExport(fields.id, {
                          keyId: trusted.key_id,
                          recheck: false,
                        });
                        setExported(response);
                        setMessage(response.limitation);
                      })
                    }
                  >
                    Export signed
                  </Button>
                </div>
              </Dialog>
            </Modal>
          </DialogTrigger>
          <Button
            className="cd-button"
            isDisabled={busy}
            onPress={() =>
              run(async () => {
                const response = await client.receiptAttach(fields.id);
                setMessage(
                  response.confirmed
                    ? `attached to ${response.attachment.commit.slice(0, 8)} on refs/notes/receipts (not pushed)`
                    : "the note could not be confirmed after the append",
                );
                await onReload();
              })
            }
          >
            Attach to commit
          </Button>
          <Button
            className="cd-button"
            isDisabled={busy}
            onPress={() =>
              run(async () => {
                const store = await client.receiptKeys();
                setKeys(store);
                const trusted = store.keys.find((key) => key.trusted);
                if (!trusted) {
                  setMessage("no trusted signing key; generate and trust one first");
                  return;
                }
                const response = await client.receiptSign(fields.id, trusted.key_id);
                setMessage(
                  response.signature_valid
                    ? "signature valid · key trusted (this never changes the verdict)"
                    : "the engine could not verify its own signature",
                );
                await onReload();
              })
            }
          >
            Sign…
          </Button>
        </div>
        <div className="cd-rcpt-live" role="status" aria-live="polite">
          {message ?? ""}
        </div>
        {error ? (
          <div className="cd-rcpt-error" role="alert">
            {error}
          </div>
        ) : null}
      </header>

      <section aria-labelledby="rcpt-claim">
        <h2 id="rcpt-claim">Claim</h2>
        <p className="cd-rcpt-claim-outcome">{fields.claim.outcome}</p>
        <dl className="cd-rcpt-facts">
          <dt>Kind</dt>
          <dd>{fields.claim.kind}</dd>
          <dt>Truth condition</dt>
          <dd>{fields.claim.truth_condition}</dd>
          <dt>Task</dt>
          <dd>
            {fields.task.id} — {fields.task.intent}
          </dd>
          {fields.claim.does?.length ? (
            <>
              <dt>Does</dt>
              <dd>{fields.claim.does.join("; ")}</dd>
            </>
          ) : null}
          {fields.claim.does_not?.length ? (
            <>
              <dt>Does not</dt>
              <dd>{fields.claim.does_not.join("; ")}</dd>
            </>
          ) : null}
        </dl>
      </section>

      <section aria-labelledby="rcpt-evidence">
        <h2 id="rcpt-evidence">Evidence</h2>
        <p className="cd-muted">
          {fields.evidence.length} record(s). An agent pass and a verifier pass are different
          pixels, not an averaged score.
        </p>
        <Table aria-label="Evidence records" className="cd-rcpt-table" selectionMode="none">
          <TableHeader>
            <Column isRowHeader>id</Column>
            <Column>kind</Column>
            <Column>status</Column>
            <Column>tier</Column>
            <Column>tool</Column>
            <Column>exit</Column>
            <Column>captured</Column>
            <Column>producer</Column>
            <Column>required</Column>
          </TableHeader>
          <TableBody>
            {fields.evidence.map((record) => (
              <Row key={record.id} className={`cd-rcpt-evidence-${record.status}`}>
                <Cell>{record.id}</Cell>
                <Cell>{record.kind}</Cell>
                <Cell>
                  <span className="cd-rcpt-evidence-status">
                    {record.status === "failed" || record.status === "errored" ? "✕ " : ""}
                    {record.status}
                  </span>
                </Cell>
                <Cell>{record.tier}</Cell>
                <Cell>{record.tool}</Cell>
                <Cell>{record.exit_code ?? "—"}</Cell>
                <Cell>{record.captured_at}</Cell>
                <Cell>{record.producer.id}</Cell>
                <Cell>{record.required ? "required" : "optional"}</Cell>
              </Row>
            ))}
          </TableBody>
        </Table>
        <p className="cd-muted">
          argv:{" "}
          {fields.evidence.flatMap((record) => record.argv ?? []).join(" ") || "no argv recorded"}
          {fields.evidence.some((record) => record.output_truncated)
            ? " · output was truncated by the collector's cap"
            : ""}
        </p>
      </section>

      {workflowEvidence.length > 0 ? (
        <section aria-labelledby="rcpt-workflow-evidence">
          <h2 id="rcpt-workflow-evidence">Workflow evidence</h2>
          <p className="cd-muted">
            {workflowEvidence.length} record(s) cite this workflow run's own executed steps (
            {workflowEvidence[0]?.run ?? "run unknown"}). The codedon engine ran the command/tool/
            check steps itself (T2) and the product performed the route/notify steps (T3); a record
            is never an independent external re-run.
          </p>
          <Table
            aria-label="Workflow step evidence citations"
            className="cd-rcpt-table"
            selectionMode="none"
          >
            <TableHeader>
              <Column isRowHeader>citation</Column>
              <Column>evidence</Column>
              <Column>tier</Column>
              <Column>log</Column>
              <Column>result</Column>
              <Column>artifacts</Column>
            </TableHeader>
            <TableBody>
              {workflowEvidence.map((citation) => (
                <Row key={citation.evidenceId} className={`cd-rcpt-evidence-${citation.status}`}>
                  <Cell>{workflowCitationLine(citation)}</Cell>
                  <Cell>{citation.evidenceId}</Cell>
                  <Cell>{citation.tier}</Cell>
                  <Cell>{citation.logDigest?.slice(0, 12) ?? "none"}</Cell>
                  <Cell>{citation.resultDigest?.slice(0, 12) ?? "none"}</Cell>
                  <Cell>
                    {citation.artifacts.length === 0
                      ? "none"
                      : citation.artifacts
                          .map(
                            (artifact) =>
                              `${artifact.path} · ${artifact.sha256.slice(0, 12)}…` +
                              (artifact.bytes === null ? "" : ` · ${artifact.bytes} bytes`),
                          )
                          .join("; ")}
                  </Cell>
                </Row>
              ))}
            </TableBody>
          </Table>
          {workflowEvidence.some((citation) => citation.tierReason !== null) ? (
            <p className="cd-muted">
              Tier: {workflowEvidence.find((citation) => citation.tierReason !== null)?.tierReason}
            </p>
          ) : null}
        </section>
      ) : null}

      <section aria-labelledby="rcpt-provenance">
        <h2 id="rcpt-provenance">Provenance</h2>
        <dl className="cd-rcpt-facts">
          <dt>Agent</dt>
          <dd>
            {fields.provenance?.agent
              ? `${fields.provenance.agent.id} · session ${fields.provenance.agent.session ?? "unknown"}`
              : "not recorded"}
          </dd>
          <dt>Model</dt>
          <dd>
            {fields.provenance?.model?.id
              ? `${fields.provenance.model.provider ?? "?"} / ${fields.provenance.model.id}`
              : "not recorded"}
          </dd>
          <dt>Approvals</dt>
          <dd>
            {(fields.provenance?.approvals ?? []).length
              ? fields.provenance?.approvals
                  ?.map((approval) => `${approval.action} by ${approval.approver}`)
                  .join("; ")
              : "none (the local OS user, when shown, is not an authenticated identity)"}
          </dd>
        </dl>
      </section>

      <section aria-labelledby="rcpt-baseline">
        <h2 id="rcpt-baseline">Baseline</h2>
        {fields.baseline ? (
          <dl className="cd-rcpt-facts">
            <dt>Base commit</dt>
            <dd>{fields.baseline.base_commit?.slice(0, 12) ?? "none"}</dd>
            <dt>Captured</dt>
            <dd>
              {fields.baseline.captured_at} by {fields.baseline.captured_by}
            </dd>
            <dt>Suite</dt>
            <dd>
              {fields.baseline.suite_sha256?.slice(0, 16) ?? "no suite pin"} ·{" "}
              {fields.baseline.suite_files?.length ?? 0} file(s) ·{" "}
              {fields.baseline.suite_skip_markers?.length ?? 0} skip marker kind(s)
            </dd>
          </dl>
        ) : (
          <p className="cd-muted">No pre-change baseline was captured.</p>
        )}
      </section>

      <section aria-labelledby="rcpt-verdict">
        <h2 id="rcpt-verdict">Verdict</h2>
        <p>
          <strong>{verdict.state}</strong> · computed by {verdict.computed_by} ·{" "}
          {detail.acceptance.accepted ? "gate accepted" : "gate NOT accepted"}
        </p>
        <CoverageBar verdict={verdict} />
        <p className="cd-rcpt-coverage-line">{coverageLine(countsOf(verdict))}</p>
        <p className="cd-muted">
          independence: {verdict.independence.grade} · oracle:{" "}
          {verdict.independence.oracle ?? "none"} · strongest evidence:{" "}
          {verdict.independence.best_tier ?? "none"} · distinct sessions:{" "}
          {verdict.independence.distinct_sessions}
        </p>
        <p className="cd-muted">
          freshness: {verdict.freshness.stale ? "stale" : "fresh"} · age{" "}
          {verdict.freshness.age_s ?? "unknown"} s · max {verdict.freshness.max_age_s ?? "none"} s
        </p>
        <p className="cd-muted">
          counted: {verdict.tally.positive} positive · {verdict.tally.negative} negative ·{" "}
          {verdict.tally.neither} neither · {verdict.tally.conflict} conflict · prose as evidence:{" "}
          {verdict.prose_used_as_evidence ? "yes (this is a bug)" : "no"}
        </p>
        <p className="cd-muted">
          admissibility: evaluator{" "}
          {verdict.admissibility.evaluator_locked ? "locked" : "NOT locked"} · edited test files{" "}
          {verdict.admissibility.test_files_touched_by_producer.length} · skips added{" "}
          {verdict.admissibility.skips_added ? "yes" : "no"} ·{" "}
          {verdict.admissibility.inadmissible.length} record(s) removed
        </p>
        <h3>Three separate facts</h3>
        <ul className="cd-rcpt-facts-list">
          {threeFacts(detail).map((fact) => (
            <li key={fact.label} className={fact.ok ? "cd-rcpt-fact-ok" : "cd-rcpt-fact-bad"}>
              <strong>{fact.label}:</strong> {fact.value}
            </li>
          ))}
        </ul>
      </section>

      {verdict.state === "contradicted" ? (
        <section aria-labelledby="rcpt-fail" className="cd-rcpt-fail">
          <h2 id="rcpt-fail">Contradicted — the evidence refuses the claim</h2>
          <p>
            Gate NOT accepted. The export is available; it never hides this contradiction. No winner
            is chosen between the sides.
          </p>
          <ul>
            {sides.map((side) => (
              <li key={side.checkId}>
                <strong>{side.checkId}</strong> ({side.kind}): {side.detail}
                <ul>
                  {side.evidence.map((record) => (
                    <li key={record.id}>
                      {record.id} · {record.status} · {record.producer} ·{" "}
                      {record.argv.join(" ") || record.tool}
                    </li>
                  ))}
                </ul>
              </li>
            ))}
          </ul>
        </section>
      ) : null}

      <section aria-labelledby="rcpt-not-verified" className="cd-rcpt-notverified">
        <h2 id="rcpt-not-verified">Not verified</h2>
        {rows.length === 0 ? (
          <p className="cd-muted">
            {verdict.state === "verified"
              ? "no gaps: every required check ran and passed with admissible evidence"
              : "no actionable gaps were recorded by the engine"}
          </p>
        ) : (
          <ul className="cd-rcpt-notverified-list">
            {rows.map((row) => (
              <li key={`${row.kind}:${row.checkId}:${row.why}`} className="cd-rcpt-notverified-row">
                <span className="cd-rcpt-notverified-kind" aria-hidden="true">
                  {row.kind === "contradiction" ? "✕" : "○"}
                </span>{" "}
                <strong>{row.checkId}</strong> — {row.why} · <em>{row.whatWouldVerify}</em> ·{" "}
                {row.estimate}
                {row.owner ? ` · ${row.owner}` : ""}
              </li>
            ))}
          </ul>
        )}
      </section>

      {detail.linked_verifications === undefined ||
      detail.linked_verifications.length === 0 ? null : (
        <section aria-label="Linked verifications">
          <h2>Linked verifications</h2>
          <p className="cd-muted">
            These objects are linked outside the receipt&apos;s signed bytes. They do not change the
            verdict or the seal.
          </p>
          <ul>
            {detail.linked_verifications.map((verification) => (
              <li key={verification.id}>
                <strong>{verification.verdict}</strong> · <code>{verification.id}</code> ·{" "}
                {verification.checks.length} check(s) · {verification.paths.length} path(s)
              </li>
            ))}
          </ul>
        </section>
      )}

      <section aria-labelledby="rcpt-limitations">
        <h2 id="rcpt-limitations">Limitations</h2>
        <ul>
          {fields.limitations?.length ? (
            fields.limitations.map((limitation) => <li key={limitation}>{limitation}</li>)
          ) : (
            <li>none recorded</li>
          )}
        </ul>
        {detail.limitations
          .filter((limitation) => !fields.limitations?.includes(limitation))
          .map((limitation) => (
            <p key={limitation} className="cd-muted">
              {limitation}
            </p>
          ))}
      </section>

      <section aria-labelledby="rcpt-signature">
        <h2 id="rcpt-signature">Signature & attestation</h2>
        <p>
          Signature: {signingLabel(signing)} · key {signing.key_id ?? "none"} · payload{" "}
          {fields.signing.signed_payload_sha256?.slice(0, 16) ?? "—"}
        </p>
        <p className="cd-muted">
          A signature proves who authored these bytes. It never proves the claim, and it never
          promotes the verdict.
        </p>
        {exported ? (
          <div className="cd-rcpt-export-result">
            <p>
              Export: {exported.signed ? "signed DSSE" : "unsigned DSSE"} · predicate{" "}
              {exported.predicate_type}
            </p>
            <p className="cd-muted">{exported.limitation}</p>
            <CopyButton text={JSON.stringify(exported.statement)} label="Copy statement JSON" />
            <CopyButton text={JSON.stringify(exported.dsse)} label="Copy DSSE envelope" />
            <CopyButton text={JSON.stringify(exported.svr)} label="Copy SVR" />
          </div>
        ) : null}
        {keys ? (
          <p className="cd-muted">
            key store: {keys.keys.length} key(s) · trusted{" "}
            {keys.keys.filter((key) => key.trusted).length}
          </p>
        ) : null}
      </section>

      <section aria-labelledby="rcpt-attachments">
        <h2 id="rcpt-attachments">Attachments</h2>
        <p>
          {attachmentLabel(attachment)} · ref {attachment.ref_name}
        </p>
        <div className="cd-rcpt-actions">
          <Button
            className="cd-button"
            onPress={() =>
              run(async () => {
                const response = await client.receiptAttachments(fields.id);
                setAttachments(response);
                setMessage(notesHeadLabel(response.notes_head_signature));
              })
            }
          >
            Read attachments
          </Button>
        </div>
        {attachments ? (
          <div>
            <p className="cd-muted">
              {attachments.repo_root ?? "no repository"} · {attachments.ref_name} · notes head:{" "}
              {notesHeadLabel(attachments.notes_head_signature)}
            </p>
            <ul>
              {attachments.attachments.map((record) => (
                <li key={record.note_line_sha256}>
                  {record.commit.slice(0, 8)} · {record.verdict} · {record.claim_kind} · line sha{" "}
                  {record.note_line_sha256.slice(0, 12)}… ·{" "}
                  {record.inline ? "inline" : "digests only"}
                </li>
              ))}
            </ul>
            <p className="cd-muted">{attachments.limitation}</p>
          </div>
        ) : null}
      </section>

      <section aria-labelledby="rcpt-recheck">
        <h2 id="rcpt-recheck">Re-check</h2>
        <p>{recheckLabel(recheck)}</p>
        {recheckDrifted(recheck) ? (
          <p className="cd-rcpt-note" role="note">
            The workspace has changed since this receipt was sealed; this verdict describes the
            older tree. A re-run is a new receipt, not a re-check.
          </p>
        ) : null}
      </section>

      <Disclosure className="cd-rcpt-raw">
        <Heading level={2}>
          <Button slot="trigger" className="cd-button">
            Raw receipt JSON
          </Button>
        </Heading>
        <DisclosurePanel>
          <RawJson value={detail.document} />
        </DisclosurePanel>
      </Disclosure>
    </section>
  );
}

function countsOf(verdict: DerivedVerdictView): {
  required: number;
  run: number;
  passed: number;
  failed: number;
  not_run: number;
  grade: string;
} {
  return {
    required: verdict.coverage.required.length,
    run: verdict.coverage.run.length,
    passed: verdict.coverage.passed.length,
    failed: verdict.coverage.failed.length,
    not_run: verdict.coverage.not_run.length,
    grade: verdict.coverage.grade,
  };
}

function CoverageBar({ verdict }: { verdict: DerivedVerdictView }): JSX.Element {
  const required = verdict.coverage.required.length;
  const segments = Math.min(required, 24);
  const plus = Math.max(0, required - segments);
  return (
    <div className="cd-rcpt-coverage">
      <div className="cd-rcpt-coverage-bar" aria-hidden="true">
        {Array.from({ length: segments }, (_, index) => {
          const check = verdict.coverage.required[index] ?? "";
          const passed = verdict.coverage.passed.includes(check);
          const failed = verdict.coverage.failed.includes(check);
          return (
            <span
              key={check}
              className={`cd-rcpt-coverage-seg ${
                passed ? "cd-rcpt-seg-pass" : failed ? "cd-rcpt-seg-fail" : "cd-rcpt-seg-notrun"
              }`}
            />
          );
        })}
        {plus > 0 ? <span className="cd-rcpt-coverage-plus">+{plus}</span> : null}
      </div>
      <p className="cd-muted">
        {coverageShort(countsOf(verdict))} (a bar is not a value; the counted line is the value)
      </p>
    </div>
  );
}

function RawJson({ value }: { value: Record<string, unknown> }): JSX.Element {
  const [open, setOpen] = useState(false);
  const text = JSON.stringify(value, null, 2);
  if (text.length > 2 * 1024 * 1024) {
    return (
      <p className="cd-muted">
        The raw document is {Math.round(text.length / 1024)} KiB; it is large enough to slow the
        shell. Download it from the receipt path rather than mounting it here.
      </p>
    );
  }
  return (
    <div>
      <Button className="cd-button" onPress={() => setOpen((current) => !current)}>
        {open ? "Hide" : "Show"} {Math.round(text.length / 1024)} KiB
      </Button>
      {open ? <pre className="cd-rcpt-raw-json">{text}</pre> : null}
    </div>
  );
}

function CopyButton({ text, label }: { text: string; label: string }): JSX.Element {
  const [copied, setCopied] = useState(false);
  return (
    <Button
      className="cd-button"
      onPress={() => {
        void navigator.clipboard?.writeText(text).then(() => setCopied(true));
      }}
    >
      {copied ? "Copied" : label}
    </Button>
  );
}

/** Exported for the keyboard journey test's tooltip: the badge explanation is text, not colour. */
export function badgeExplanation(tone: string): string {
  switch (tone) {
    case "verified":
      return "every required check passed with admissible evidence and the re-check is current";
    case "partial":
      return "positive evidence exists but a ceiling applies";
    case "unverified":
      return "no admissible evidence either way";
    case "contradicted":
      return "admissible evidence contradicts the claim";
    case "unassessable":
      return "the evidence path is broken";
    default:
      return "nothing has been collected";
  }
}

/** A tooltip wrapper used by the list rows. */
export function BadgeTooltip({
  tone,
  children,
}: {
  tone: string;
  children: JSX.Element;
}): JSX.Element {
  return (
    <TooltipTrigger delay={600}>
      {children}
      <Tooltip className="cd-tooltip">{badgeExplanation(tone)}</Tooltip>
    </TooltipTrigger>
  );
}
