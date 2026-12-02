/**
 * The React Aria widget contract for the file tree.
 *
 * RAC 1.22's `TreeItem` renders its visible content only through `TreeItemContent` (the collection
 * builder consumes raw children). This test is the tripwire for that requirement: if a future RAC
 * release changes it, the tree would render empty rows and every aria snapshot would lose its labels
 * — exactly the kind of regression gate R6-1 names. It also records the tree's actual role
 * (`treegrid`, RAC's implementation of the tree pattern) so the e2e assertions are not guesses.
 */
import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { Tree, TreeHeader, TreeItem, TreeItemContent } from "react-aria-components";

describe("the React Aria tree contract", () => {
  it("renders item content inside TreeItemContent and exposes a treegrid", () => {
    render(
      <Tree aria-label="Files" selectionMode="single" expandedKeys={new Set(["src"])}>
        <TreeHeader>Project</TreeHeader>
        <TreeItem id="src" textValue="src">
          <TreeItemContent>
            <span>src</span>
          </TreeItemContent>
          <TreeItem id="src/main.rs" textValue="main.rs">
            <TreeItemContent>
              <span>main.rs</span>
            </TreeItemContent>
          </TreeItem>
        </TreeItem>
      </Tree>,
    );
    const tree = screen.getByRole("treegrid", { name: "Files" });
    expect(tree).toBeInTheDocument();
    expect(screen.getByRole("row", { name: "src" })).toBeInTheDocument();
    expect(screen.getByRole("row", { name: "main.rs" })).toBeInTheDocument();
    expect(screen.getByText("main.rs")).toBeVisible();
  });
});
