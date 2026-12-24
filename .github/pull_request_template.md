<!--
See [batch instructions](../AGENTS.md#a-batch-end-to-end) for titles, labels and issue references.
Delete the comments and any section that doesn't apply.
-->

<!-- For backlog work, give the batch ID and issue references here. -->

## What changed

<!-- What a person or a client sees, then specs and user guides changed (or why none needed to).
For a change to what people see, say whether it [needs approval](../AGENTS.md#what-needs-approval) and why.
List each choice made without asking the owner, and what else it could have been.
If it does and no screenshot can show it, write "Waiting for the owner." here. -->

## Screenshots

Waiting for the owner.

<!--
Where no approval is needed, the line above says "No approval needed:" and why.
For visible changes open a draft with the visible label, then replace this section with
bun scripts/pr-screenshots.mjs NUMBER DIRECTORY --publish, which marks it ready.
Inspect every image for private data first. See [Screenshots](../AGENTS.md#screenshots).
The script shows the first pair here and groups the other states by device.

| View | Before | After |
| --- | --- | --- |
| Main change · Desktop | Previous appearance | New appearance |

Omit the section for nonvisual changes.
-->

## Reviews

<!-- Follow [review instructions](../specs/practices.md#review). Remove unused rounds. -->

- **/simplify:** <!-- what it changed, what it skipped and why; or "skipped: mostly deletes or rewords" -->
- **Round 1 (`/code-review xhigh`):** <!-- each finding, fixed or why left -->
- **Round 2 (`/code-review high`):**
- **Round 3 (`/code-review high`):** <!-- if needed: name the fixes made after it, which weren't reviewed again -->
- **/security-review:**

## Checks

<!-- The checks from [CI](../specs/practices.md#ci) that ran and passed. Name any that didn't run, and why. -->

## Hand checks

<!-- The checks from [hand checks](../specs/hand-checks.md) this change needs, by name: which were run and where the results are. -->

## Left

- **Issue lines finished:** <!-- each, by issue -->
- **For a later batch:**
- **Questions for the owner:** <!-- each with a recommendation -->
- **Design problems:**
