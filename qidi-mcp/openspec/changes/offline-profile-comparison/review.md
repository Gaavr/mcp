# Plan corrections

Resolve these review findings before starting implementation. Task references
use the original numbering. Keep implementation checkboxes unchecked.

- [x] R1 Keep 1.3 focused on equal inputs to the diff engine. Move the overridden-parent regression case into 2.2 after effective-value resolution.
- [x] R2 Define effective-value merging in design.md and 2.2. Distinguish existing graph validation from new value merging. Specify parent order, child precedence, metadata exclusions, nulls and arrays with test expectations.
- [x] R3 Give 3.1 an observable negative test for printer client construction, network attempts and process spawning. Identify the test boundary and failure condition for each.
- [x] R4 Give 3.2 self-contained temporary fixtures for success and failure. Specify a before/after tree and byte comparison independent of the later shared fixtures in 3.3.
- [x] R5 Make 2.3 create its own synthetic Q2, Q2C and Combo fixtures and state expected selector outcomes without assuming an existing fixture set.
- [x] R6 Rewrite 5.2 as local verification commands with simulated macOS and Linux root layouts. Require no hardware, second host or results file.
- [x] R7 Clarify 2.1 using two selector cases. An explicit origin distinguishes bundled from user presets. Multiple matching roots of the same origin remain ambiguous.
- [x] R8 (finding 1) Drop the simulated macOS and Linux profile-layout module and its duplicated verification commands. Platform root discovery remains covered by existing root tests; comparison tests use explicit synthetic roots only.
- [x] R9 (finding 2) Remove the process-launch boundary and spawn guard; no production spawn abstraction is introduced. Verify no spawning with sentinel `PATH` executable shims creating marker files plus a static check that comparison modules contain no process-launch call. Apply to tasks 3.1, 3.2 and 4.3 and design.
- [x] R10 (finding 3) Confine `PATH` and proxy shims to a dedicated integration test binary run single-threaded or behind a serialized environment guard with restore-on-drop; no other test binary mutates process environment and subprocess assertions never leak into sibling tests.
- [x] R11 (finding 4) Require every synthetic configuration to set non-empty explicit root lists for both slicers and CLI and MCP child processes to run with synthetic `HOME` and `XDG_CONFIG_HOME` inside the test temporary directory. Add the rule to tasks 2.1, 2.7, 3.2-3.4, 4.1, 4.2, 4.4, design and spec.
- [x] R12 (finding 5) Add the synthetic-only constraint to original task 2.1: resolve against synthetic roots in a test-owned temporary directory with a synthetic configuration, never the operator's real profile roots.
- [x] R13 (finding 6) Move the shared library comparison handler, composition seam and in-process CLI and MCP entry signatures into task 3.1; tasks 4.1-4.3 implement and test the transports against them.
- [x] R14 (finding 7) Split original task 2.2 into merge implementation (new 2.2) and separate test tasks: merge and override semantics (2.3), null and array handling (2.4), validation failure fixtures (2.5) and overridden-parent regression (2.6); the Q2, Q2C and Combo fixture task becomes 2.7.
- [x] R15 (finding 8) Remove the duplicated profile-layout test text from task 5.2; following R8 the simulated layout module is dropped and 5.2 contains only the local verification commands, synthetic-only test rule and reporting rules.
