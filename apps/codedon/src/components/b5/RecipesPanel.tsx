/**
 * The recipes view (phase B5): the 12 library round-trip crates as **evidence runs**.
 *
 * A run copies the crate into the data directory, runs `cargo run --quiet` (offline unless the
 * user allows network), caps at 600 s and writes a `recipe-evidence/1` document whose artifact
 * paths + SHA-256s the card shows. There is no fabricated receipt: the evidence is a document, and
 * a run needs the explicit confirmation token.
 */
import type { JSX } from "react";
import { useState } from "react";
import { Button } from "react-aria-components";

import type { RecipeDetailResponse } from "../../lib/api/generated/RecipeDetailResponse";
import type { RecipeView } from "../../lib/api/generated/RecipeView";
import { recipeLastRunRows, recipesEmptyNote, recipeRunRequest } from "../../lib/model/b5";
import { useCommandClient, useShellDispatch } from "../useShell";
import { usePolled } from "../b3/common";
import "./b5.css";

const RECIPES_POLL_MS = 30_000;

export function RecipesPanel(): JSX.Element {
  const client = useCommandClient();
  const dispatch = useShellDispatch();
  const recipes = usePolled(() => client.recipesList({}), RECIPES_POLL_MS, []);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [detail, setDetail] = useState<RecipeDetailResponse | null>(null);
  const [detailError, setDetailError] = useState<string | null>(null);
  const [allowNetwork, setAllowNetwork] = useState(false);
  const [confirmed, setConfirmed] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const list = recipes.data?.recipes ?? [];
  const selected = list.find((recipe) => recipe.id === selectedId) ?? null;

  async function select(recipe: RecipeView): Promise<void> {
    setSelectedId(recipe.id);
    setDetail(null);
    setDetailError(null);
    setError(null);
    try {
      setDetail(await client.recipeGet(recipe.id));
    } catch (failure) {
      setDetailError(failure instanceof Error ? failure.message : String(failure));
    }
  }

  async function run(recipe: RecipeView): Promise<void> {
    const request = recipeRunRequest(allowNetwork, confirmed);
    if (request.error !== null) {
      setError("tick the confirmation checkbox first: a recipe run is a mutating action");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const response = await client.recipeRun(recipe.id, request.request);
      recipes.reload();
      dispatch({
        type: "announce",
        text: `Recipe ${recipe.id} started as job ${response.job.id}.`,
      });
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="cd-b5" aria-label="Recipes">
      <div className="cd-b5-head">
        <h1 className="cd-b5-title">Recipes</h1>
        <span className="cd-b5-muted">
          {recipes.data === null
            ? "reading the library root…"
            : `${list.length} recipe crate(s) · evidence runs only`}
        </span>
      </div>
      <div className="cd-b5-toolbar">
        <Button onPress={() => recipes.reload()}>Refresh</Button>
        {recipes.error === null ? null : <span className="cd-b5-error">{recipes.error}</span>}
      </div>
      <div className="cd-b5-panes">
        <div className="cd-b5-pane" role="region" aria-label="Recipe list">
          {recipes.data !== null && list.length === 0 ? (
            <p className="cd-b5-muted">
              {recipesEmptyNote(recipes.data.root_configured, recipes.data.note)}
            </p>
          ) : (
            <ul className="cd-b5-list" aria-label="Recipes">
              {list.map((recipe) => (
                <li key={recipe.id}>
                  <Button
                    aria-pressed={recipe.id === selectedId}
                    onPress={() => {
                      void select(recipe);
                    }}
                  >
                    <span>{recipe.title}</span>
                    <code className="cd-b5-muted">{recipe.id}</code>
                  </Button>
                </li>
              ))}
            </ul>
          )}
        </div>
        <div className="cd-b5-pane" role="region" aria-label="Recipe">
          {selected === null ? (
            <p className="cd-b5-muted">
              Pick a recipe to see its README, provenance and the last evidence run.
            </p>
          ) : (
            <section aria-label="Recipe detail">
              <h2 className="cd-b5-title">{selected.title}</h2>
              {selected.description === undefined || selected.description === null ? null : (
                <p>{selected.description}</p>
              )}
              <dl className="cd-b5-facts">
                <dt>Id</dt>
                <dd>
                  <code>{selected.id}</code>
                </dd>
                {selected.scrap_id === undefined || selected.scrap_id === null ? null : (
                  <>
                    <dt>Scrap</dt>
                    <dd>
                      <code>{selected.scrap_id}</code>
                    </dd>
                  </>
                )}
                {selected.license === undefined || selected.license === null ? null : (
                  <>
                    <dt>Licence</dt>
                    <dd>{selected.license}</dd>
                  </>
                )}
                {selected.closure.length === 0 ? null : (
                  <>
                    <dt>Closure</dt>
                    <dd>{selected.closure.join(", ")}</dd>
                  </>
                )}
              </dl>
              <div className="cd-b5-actions" style={{ marginTop: 8 }}>
                <label className="cd-b5-muted">
                  <input
                    type="checkbox"
                    checked={allowNetwork}
                    onChange={(event) => {
                      setAllowNetwork(event.target.checked);
                    }}
                  />{" "}
                  Allow network (otherwise `--offline`)
                </label>
                <label className="cd-b5-muted">
                  <input
                    type="checkbox"
                    checked={confirmed}
                    onChange={(event) => {
                      setConfirmed(event.target.checked);
                    }}
                  />{" "}
                  I confirm this evidence run
                </label>
                <Button
                  isDisabled={busy || !confirmed}
                  onPress={() => {
                    void run(selected);
                  }}
                >
                  Run recipe
                </Button>
              </div>
              {error === null ? null : <p className="cd-b5-error">{error}</p>}
              {recipeLastRunRows(selected).length === 0 ? (
                <p className="cd-b5-muted">No evidence run recorded yet.</p>
              ) : (
                <dl className="cd-b5-facts" aria-label="Last evidence run">
                  {recipeLastRunRows(selected).map((row) => (
                    <div key={row.label} style={{ display: "contents" }}>
                      <dt>{row.label}</dt>
                      <dd>{row.value}</dd>
                    </div>
                  ))}
                </dl>
              )}
              {detailError === null ? null : <p className="cd-b5-error">{detailError}</p>}
              {detail === null ? null : (
                <section aria-label="Recipe README">
                  <h3 className="cd-b5-group-title">README</h3>
                  <pre className="cd-b5-pre">{detail.readme}</pre>
                  {detail.provenance.length === 0 ? null : (
                    <p className="cd-b5-muted">Provenance: {detail.provenance.join(", ")}</p>
                  )}
                </section>
              )}
            </section>
          )}
        </div>
      </div>
    </section>
  );
}
