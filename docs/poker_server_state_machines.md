# Poker Server State Machines

Code-derived reference for the state values and transitions in `poker-server`,
based on `main` at `5731bdf` (server implementation through Task 5 and the
fixture engine). It covers three machines that govern a hand:

- Table lifecycle (`Lifecycle`)
- Seat status within a hand (`SeatStatus`)
- Hand streets and phase (`Street` + `Phase`)

Solid transitions exist in current code. Transitions labelled **declared** or
**Task 7** describe enum variants and guards that exist in the current code but
are not yet emitted by production code; the actor lifecycle lands in Task 7.

---

## 1. Table lifecycle (`Lifecycle`)

Defined in `poker-server/src/protocol.rs`. The table moves between readiness
states and a live hand; the two post-hand states are declared and respected by
guards but have no production writer yet.

```mermaid
stateDiagram-v2
    state "Waiting · active seats < 2" as Waiting
    state "Ready · active seats ≥ 2" as Ready
    state "InHand · hand live, refresh no-op" as InHand
    state "BetweenHands · declared, no writer yet" as BetweenHands
    state "Finished · declared, blocks mutations" as Finished

    [*] --> Waiting: TableState::new()
    Waiting --> Ready: refresh_lifecycle() · active ≥ 2
    Ready --> Waiting: refresh_lifecycle() · active < 2
    Ready --> InHand: start_hand() · ≥ 2 active seats
    InHand --> InHand: join / add_bot / leave / sit_out / sit_in · slot flags only
    InHand --> BetweenHands: Task 7 finish_hand() · declared, no writer yet
    InHand --> Finished: Task 7 finish / end · declared, no writer yet
    BetweenHands --> InHand: start_hand() · allowed by current guards

    note right of Finished
      ensure_not_finished() rejects mutations
      on Finished with table_finished.
    end note
```

**Rules in code**

- **Active seats:** `occupied && !sitting_out && stack > 0`.
- **Recompute:** `join`, `add_bot`, non-`InHand` `leave`, `sit_out`, and
  `sit_in` call `refresh_lifecycle()`, which flips between `Waiting` and `Ready`
  by active-seat count.
- **Deal:** `start_hand()` requires two active seats and a non-`InHand`,
  non-`Finished` table, then sets `lifecycle = InHand` and increments
  `hand_number`.
- **Refusals:** mutating a finished table returns `table_finished`.
  `start_hand()` while `InHand` or with fewer than two active seats returns a
  correctable `illegal_action` carrying `seq` and the live turn.
- **InHand seating:** joins become `pending_join`; leaves fold and become
  `pending_leave`; `sit_out`/`sit_in` only flip a slot flag. None of these
  leave `InHand`.
- **Declared only:** `BetweenHands` and `Finished` have no writer in this slice;
  Task 7's actor lifecycle emits them. Current guards would accept `start_hand()`
  from `BetweenHands` if that state exists.

---

## 2. Seat status within a hand (`SeatStatus`)

Defined in `poker-server/src/protocol.rs`. Each seat starts from its stack when
a hand is dealt, then changes only through betting actions and forced folds.

```mermaid
stateDiagram-v2
    direction LR
    state "Active · can_act = true" as Active
    state "Folded · cannot act, out of pot" as Folded
    state "AllIn · cannot act, contests pot" as AllIn
    state "SittingOut · not dealt in, out of pot" as SittingOut

    [*] --> Active: new_hand() · starting stack > 0
    [*] --> SittingOut: new_hand() · stack == 0 or sitting out
    Active --> Active: check / call / raise · chips remain
    Active --> Folded: fold / forced fold
    Active --> AllIn: call / raise / all-in / blind or ante · stack hits 0

    note right of SittingOut
      Next new_hand() re-derives status from the
      starting stack: stack > 0 → Active,
      stack == 0 → SittingOut.
    end note

    note right of AllIn
      Folded and AllIn are terminal within the hand.
      in_hand = Active | AllIn; one remaining
      contender completes the hand.
    end note
```

**Rules in code**

- **Deal:** `new_hand()` marks a starting stack above zero `Active`; a zero
  stack is `SittingOut`. `TableState::start_hand()` passes `0` for empty,
  sitting-out, and busted seats.
- **Action:** `apply()` can set `Folded` on fold, or `AllIn` when a call, raise,
  all-in, or blind/ante posting leaves zero chips.
- **Forced fold:** `fold()` (used by mid-hand `leave`) rejects already-`Folded`,
  `AllIn`, `SittingOut`, and zero-chip seats with `illegal_action`.
- **Actability:** `can_act` is `Active && stack > 0`. `in_hand_count` counts
  `Active | AllIn`; at one remaining contender the hand completes.
- **Mid-hand join:** a joiner gets `pending_join`, is skipped by hand-row
  lookup, and is projected as `SittingOut` until the next deal.
- **Projection fallback:** outside a live hand, `slot_status()` returns
  `SittingOut` when `sitting_out || pending_join`, otherwise `Active`.

---

## 3. Hand streets and phase (`Street` + `Phase`)

`Street` is defined in `poker-server/src/protocol.rs`; `Phase` is defined in
`poker-server/src/engine/mod.rs`. Inside `Lifecycle::InHand`, the engine moves
through four streets while `Phase::Betting` and ends at `Phase::Complete`.

```mermaid
stateDiagram-v2
    direction LR
    state "Preflop · Phase::Betting" as Preflop
    state "Flop · Phase::Betting" as Flop
    state "Turn · Phase::Betting" as Turn
    state "River · Phase::Betting" as River
    state "Phase::Complete · turn = None, terminal" as Complete

    [*] --> Preflop: new_hand()
    Preflop --> Flop: auto_advance() · deal 3
    Flop --> Turn: auto_advance() · deal 1
    Turn --> River: auto_advance() · deal 1
    River --> Complete: auto_advance() · showdown
    Preflop --> Complete: apply() / fold() · one contender remains
    Flop --> Complete: apply() / fold() · one contender remains
    Turn --> Complete: apply() / fold() · one contender remains
    River --> Complete: apply() / fold() · one contender remains

    note right of Complete
      auto_advance() is a no-op while turn.is_some()
      or Phase::Complete. complete_by_fold() and
      showdown() both set turn = None.
    end note
```

**Rules in code**

- **Start:** `new_hand()` returns `Street::Preflop` with `Phase::Betting`,
  blinds posted, and hole cards dealt.
- **Early completion:** `apply()` and forced `fold()` call
  `finish_after_action()`; if `in_hand_count == 1`, `complete_by_fold()` sets
  `Phase::Complete` and `turn = None`.
- **Advance:** `auto_advance()` requires `turn == None` and `Phase::Betting`.
  Preflop deals 3, Flop deals 1, Turn deals 1; River runs `showdown()` and emits
  `showdown` + `hand.complete`.
- **Manual step:** `step()` resolves each seat at most once — `check` when
  `bet == current_bet`, otherwise `call` — then calls `auto_advance()`.
- **Server view:** `live_hand(state)` returns the hand only while
  `lifecycle == InHand`; snapshots omit `turn` when `hand.turn` is `None`.
- **Events:** advances emit `cards.dealt` for the new board and
  `street.advanced`; actions emit `action`; completion emits `hand.complete`.

---

## Where this lives in code

| State / rule | Code location | What it owns |
|---|---|---|
| `Lifecycle` | `poker-server/src/protocol.rs:156` | Wire enum: Waiting, Ready, InHand, BetweenHands, Finished. |
| `SeatStatus` | `poker-server/src/protocol.rs:138` | Wire enum: Active, Folded, AllIn, SittingOut. |
| `Street` | `poker-server/src/protocol.rs:128` | Wire enum: Preflop, Flop, Turn, River. |
| `Phase` | `poker-server/src/engine/mod.rs:28` | Engine enum: Betting, Complete. |
| Lifecycle transitions | `poker-server/src/table/state.rs:373`, `:388` | `refresh_lifecycle()` and `start_hand()`; guards at `:454`, `:467`, `:479`. |
| Seat lifecycle in engine | `poker-server/src/engine/fixture.rs:32`, `:219`, `:338` | `new_hand()`, `apply()`, `fold()`; helpers at `:492`, `:497`, `:513`. |
| Street and completion | `poker-server/src/engine/fixture.rs:378`, `:451`, `:539`, `:555`, `:598` | `auto_advance()`, `step()`, `finish_after_action()`, `complete_by_fold()`, `showdown()`. |
| Projection gate | `poker-server/src/views.rs:734`, `:742`, `:753` | `live_hand()`, `row_for()`, `slot_status()`. |
