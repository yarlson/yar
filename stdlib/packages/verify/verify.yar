package verify

// Step is one action that a system can take, and the state after it.
pub struct Step[S] {
    pub action str
    pub state S
}

// Model describes every state that a system can be in. key names a state: equal
// keys must mean equal states. Reports show the key.
pub struct Model[S] {
    pub start []S
    pub next fn(S) []Step[S]
    pub key fn(S) str
    // 0 means 100000.
    pub max_states i32
}

// The states in the order in which they were found, so a parent comes before
// its children and leads to them on a shortest path.
struct Graph[S] {
    states []S
    keys []str
    parents []i32
    actions []str
    next [][]i32
    problem str
}

fn explore[S](model Model[S], stop fn(S) bool) Graph[S] {
    graph := Graph[S]{
        states: clone(model.start), keys: []str{}, parents: []i32{},
        actions: []str{}, next: [][]i32{}, problem: "",
    }
    limit := model.max_states
    if limit <= 0 {
        limit = 100000
    }
    known := map[str]i32{}
    key := model.key
    next := model.next
    if len(graph.states) == 0 {
        graph.problem = "the model has no start state"
    }
    for i := 0; i < len(graph.states); i += 1 {
        graph.keys = append(graph.keys, key(graph.states[i]))
        graph.parents = append(graph.parents, -1)
        graph.actions = append(graph.actions, "start")
        known[graph.keys[i]] = i
    }
    for i := 0; i < len(graph.states); i += 1 {
        targets := []i32{}
        if !stop(graph.states[i]) {
            steps := next(graph.states[i])
            for j := 0; j < len(steps); j += 1 {
                name := key(steps[j].state)
                target := len(graph.states)
                if has(known, name) {
                    target = known[name] or |err| {
                        return graph
                    }
                } else {
                    if target >= limit {
                        graph.problem = "stopped after ${limit} states, so the result is unknown; raise max_states or make the model smaller"
                        return graph
                    }
                    known[name] = target
                    graph.states = append(graph.states, clone(steps[j].state))
                    graph.keys = append(graph.keys, name)
                    graph.parents = append(graph.parents, i)
                    graph.actions = append(graph.actions, steps[j].action)
                }
                targets = append(targets, target)
            }
        }
        graph.next = append(graph.next, targets)
    }
    return graph
}

fn nowhere[S](state S) bool {
    return false
}

fn trace[S](graph Graph[S], state i32) str {
    path := []i32{}
    for i := state; i >= 0; i = graph.parents[i] {
        path = append(path, i)
    }
    text := ""
    for i := len(path) - 1; i >= 0; i -= 1 {
        text += "\n        ${graph.actions[path[i]]}: ${graph.keys[path[i]]}"
    }
    return text
}

// always reports the shortest way to a state in which the condition is false.
// The result is empty when the condition holds in every state.
pub fn always[S](model Model[S], holds fn(S) bool) str {
    graph := explore[S](model, fn(state S) bool { return !holds(state) })
    for i := 0; i < len(graph.states); i += 1 {
        if !holds(graph.states[i]) {
            return "the condition is false after:" + trace[S](graph, i)
        }
    }
    return graph.problem
}

// never_stuck reports a state that has no next step and is not a wanted end.
pub fn never_stuck[S](model Model[S], is_end fn(S) bool) str {
    graph := explore[S](model, fn(state S) bool { return nowhere[S](state) })
    for i := 0; i < len(graph.next); i += 1 {
        if len(graph.next[i]) == 0 && !is_end(graph.states[i]) {
            return "no step is possible after:" + trace[S](graph, i)
        }
    }
    return graph.problem
}

// can_reach reports a state from which no sequence of steps leads to the goal.
pub fn can_reach[S](model Model[S], goal fn(S) bool) str {
    graph := explore[S](model, fn(state S) bool { return nowhere[S](state) })
    if graph.problem != "" {
        return graph.problem
    }
    before := [][]i32{}
    for i := 0; i < len(graph.states); i += 1 {
        before = append(before, []i32{})
    }
    found := []bool{}
    pending := []i32{}
    for i := 0; i < len(graph.states); i += 1 {
        for j := 0; j < len(graph.next[i]); j += 1 {
            target := graph.next[i][j]
            before[target] = append(before[target], i)
        }
        reached := goal(graph.states[i])
        found = append(found, reached)
        if reached {
            pending = append(pending, i)
        }
    }
    for i := 0; i < len(pending); i += 1 {
        sources := before[pending[i]]
        for j := 0; j < len(sources); j += 1 {
            if !found[sources[j]] {
                found[sources[j]] = true
                pending = append(pending, sources[j])
            }
        }
    }
    for i := 0; i < len(found); i += 1 {
        if !found[i] {
            return "the goal is out of reach after:" + trace[S](graph, i)
        }
    }
    return ""
}

// eventually reports a way to avoid the goal for ever: a state without a next
// step, or a loop. Every step that stays possible can be put off for ever.
pub fn eventually[S](model Model[S], goal fn(S) bool) str {
    graph := explore[S](model, fn(state S) bool { return goal(state) })
    if graph.problem != "" {
        return graph.problem
    }
    // Remove the states whose steps all lead to the goal, until none is left.
    left := []i32{}
    before := [][]i32{}
    settled := []i32{}
    for i := 0; i < len(graph.states); i += 1 {
        before = append(before, []i32{})
        left = append(left, len(graph.next[i]))
        if goal(graph.states[i]) {
            settled = append(settled, i)
        } else if left[i] == 0 {
            return "the goal is not reached, and no step is possible, after:" + trace[S](graph, i)
        }
    }
    for i := 0; i < len(graph.states); i += 1 {
        for j := 0; j < len(graph.next[i]); j += 1 {
            target := graph.next[i][j]
            before[target] = append(before[target], i)
        }
    }
    for i := 0; i < len(settled); i += 1 {
        sources := before[settled[i]]
        for j := 0; j < len(sources); j += 1 {
            left[sources[j]] -= 1
            if left[sources[j]] == 0 {
                settled = append(settled, sources[j])
            }
        }
    }
    for i := 0; i < len(left); i += 1 {
        if left[i] > 0 {
            return "the goal can be avoided for ever after:" + loop_trace[S](graph, left, i)
        }
    }
    return ""
}

// Every state that is left has a next state that is left, so a walk repeats.
fn loop_trace[S](graph Graph[S], left []i32, first i32) str {
    text := trace[S](graph, first)
    seen := map[i32]bool{first: true}
    at := first
    for true {
        for j := 0; j < len(graph.next[at]); j += 1 {
            if left[graph.next[at][j]] > 0 {
                at = graph.next[at][j]
                break
            }
        }
        if has(seen, at) {
            return text + "\n        and then again: ${graph.keys[at]}"
        }
        seen[at] = true
        text += "\n        then: ${graph.keys[at]}"
    }
    return text
}
