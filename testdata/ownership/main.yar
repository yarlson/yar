package main

struct Node {
    value i32
    next *Node
}

struct Team {
    name str
    members []str
}

fn total(values []i32) i32 {
    sum := 0
    for i := 0; i < len(values); i += 1 {
        sum += values[i]
    }
    return sum
}

fn set_first(values []i32, value i32) void {
    values[0] = value
}

fn make_team(move members []str) Team {
    return Team{name: "kept", members: members}
}

fn push(move head *Node, value i32) *Node {
    return &Node{value: value, next: head}
}

fn members(team Team) []str {
    return clone(team.members)
}

error Boom
struct Pair {
    left []i32
    right []i32
    tag i32
}
struct Box2 {
    pair Pair
    name str
}
enum Shape {
    Many { items []str }
    One { item str }
    Empty
}
interface Sink {
    put(text str) void
    total() i32
}
struct Mem {
    lines []str
}
fn (m *Mem) put(text str) void {
    (*m).lines = append((*m).lines, text)
}
fn (m *Mem) total() i32 {
    return len((*m).lines)
}
fn keep(move xs []i32) i32 {
    return len(xs)
}
fn fail(on bool) !i32 {
    if on {
        return error.Boom
    }
    return 1
}
fn fresh(n i32) []i32 {
    out := []i32{}
    for i := 0; i < n; i += 1 {
        out = append(out, i)
    }
    return out
}
fn clear(p *Pair) void {
    (*p).left = []i32{}
}
fn grow(p *Pair) i32 {
    (*p).left = append((*p).left, 1)
    return len((*p).left)
}

fn check_values() i32 {
    values := []i32{1, 2, 3}
    if total(values) != 6 || total(values) != 6 {
        return 1
    }
    set_first(values, 10)
    if values[0] != 10 {
        return 2
    }

    copied := clone(values)
    copied[0] = 1
    if values[0] != 10 {
        return 3
    }

    names := []str{"ada"}
    team := make_team(names)
    names = []str{"bob"}
    if team.members[0] != "ada" || names[0] != "bob" {
        return 4
    }
    if len(members(team)) != 1 {
        return 5
    }
    team.members = append(team.members, "eve")

    var head *Node = nil
    for i := 0; i < 100000; i += 1 {
        head = push(head, i)
    }
    if head.value != 99999 {
        return 6
    }

    text := "shared"
    other := text
    if text != other {
        return 7
    }
    return 0
}

fn check_basic() i32 {
    a := fresh(3)
    b := clone(a)
    b[0] = 9
    if a[0] != 0 || keep(a) != 3 || b[0] != 9 { return 1 }
    return 0
}

fn check_reassign() i32 {
    a := fresh(3)
    keep(a)
    a = fresh(2)
    if len(a) != 2 { return 1 }
    return 0
}

fn exit_mid_go(i i32) !void {
    names := []str{"a" + to_str(i), "b"}
    x := exit_mid_combine(fresh(4), "t" + to_str(i), fail(i == 1)?, names)
    if x == 0 { return error.Boom }
    return
}
fn exit_mid_combine(move a []i32, s str, n i32, names []str) i32 {
    return len(a) + len(s) + n + len(names)
}

fn check_exit_mid() i32 {
    for i := 0; i < 3; i += 1 {
        exit_mid_go(i) or |err| { continue }
    }
    return 0
}

fn check_break() i32 {
    total := 0
    for i := 0; i < 10; i += 1 {
        s := "x" + to_str(i)
        xs := fresh(i)
        if i == 3 { continue }
        if len(s + "y") == 3 && i == 7 { break }
        total += len(xs)
    }
    if total != 18 { return 1 }
    return 0
}

fn check_match_move() i32 {
    s := Shape.Many([]str{"a", "b" + "c"})
    match s {
    case Shape.Many(m) {
        t := m.items
        if t[1] != "bc" { return 1 }
    }
    else { return 2 }
    }
    s = Shape.One("q" + to_str(1))
    match s {
    case Shape.One(o) { if o.item != "q1" { return 3 } }
    else { return 4 }
    }
    return 0
}

fn closure_apply(f fn() i32) i32 {
    return f()
}

fn check_closure() i32 {
    a := fresh(2)
    f := fn() i32 {
        return len(a)
    }
    g := clone(f)
    if f() + g() + closure_apply(fn() i32 { return 3 }) != 7 { return 1 }
    hs := []fn() i32{f, g}
    if hs[0]() + hs[1]() != 4 { return 2 }
    return 0
}

fn check_iface() i32 {
    var s Sink = &Mem{lines: []str{}}
    s.put("a" + to_str(1))
    s.put("b")
    t := clone(s)
    t.put("c")
    if s.total() != 2 || t.total() != 3 { return 1 }
    all := []Sink{s, t}
    if all[1].total() != 3 { return 2 }
    return 0
}

fn ref_set(p *i32) void {
    (*p) = 5
}

fn check_ref() i32 {
    x := 1
    p := &x
    ref_set(p)
    x += 1
    if *p != 6 || x != 6 { return 1 }
    q := Pair{left: fresh(1), right: fresh(1), tag: 0}
    r := &q
    clear(r)
    grow(&q)
    if len(q.left) != 1 { return 2 }
    m := Mem{lines: []str{}}
    var s Sink = &m
    s.put("a" + to_str(1))
    if len(m.lines) != 1 { return 3 }
    return 0
}

fn list_count(list *Node) i32 {
    n := 0
    node := list
    for node != nil {
        n += 1
        node = node.next
    }
    return n
}

fn check_list() i32 {
    var head *Node = nil
    for i := 0; i < 200000; i += 1 {
        head = &Node{value: i, next: head}
    }
    n := 0
    if list_count(head) != 200000 { return 1 }
    c := clone(head)
    if list_count(c) != 200000 { return 2 }
    return 0
}

fn chan_done() i32 {
    return 0
}

fn check_chan() i32 {
    c := chan_new[[]str](2)
    chan_send(c, []str{"a" + to_str(1)}) or |err| { return 1 }
    chan_send(c, []str{"b" + to_str(1)}) or |err| { return 1 }
    v := chan_recv(c) or |err| { return 2 }
    chan_close(c)
    chan_send(c, v) or |err| { return chan_done() }
    return 9
}

fn check_tasks() i32 {
    r := taskgroup [][]i32 {
        for i := 0; i < 20; i += 1 {
            spawn fresh(i)
        }
    }
    total := 0
    for i := 0; i < len(r); i += 1 { total += len(r[i]) }
    if total != 190 { return 1 }
    a := fresh(5)
    k := taskgroup []i32 {
        spawn keep(a)
    }
    if k[0] != 5 { return 2 }
    return 0
}

fn race_slow(n i32) i32 {
    race_sleep_ms(n)
    return len(fresh(n))
}
fn race_sleep_ms(n i32) void {
    c := chan_new[i32](1)
    for i := 0; i < n * 100; i += 1 {
        chan_send(c, i) or |err| { return }
        chan_recv(c) or |err| { return }
    }
}

fn check_race() i32 {
    a := fresh(5)
    r := race i32 {
        spawn race_slow(1)
        spawn race_slow(200)
        spawn race_slow(300)
    }
    if r != 1 { return 1 }
    return 0
}

fn check_maps() i32 {
    m := map[str][]str{}
    for i := 0; i < 50; i += 1 {
        m["k" + to_str(i % 7)] = []str{"v" + to_str(i)}
    }
    n := clone(m)
    delete(m, "k1")
    ks := keys(n)
    if len(ks) != 7 || len(m) != 6 { return 1 }
    v := n["k1"] or |err| { return 2 }
    if v[0] != "v43" { return 3 }
    return 0
}

fn check_arrays() i32 {
    a := [2][]i32{fresh(1), fresh(2)}
    b := a
    if len(b[1]) != 2 { return 1 }
    b[0] = append(b[0], 4)
    c := clone(b)
    if len(c[0]) != 2 { return 2 }
    return 0
}

fn check_nested() i32 {
    b := Box2{pair: Pair{left: fresh(2), right: fresh(3), tag: 7}, name: "n" + to_str(3)}
    l := b.pair.left
    keep(b.pair.left)
    if b.pair.tag != 7 || len(b.pair.right) != 3 || b.name != "n3" { return 1 }
    b.pair.left = fresh(9)
    q := b
    if len(q.pair.left) != 9 { return 2 }
    return 0
}

fn check_strings() i32 {
    s := "abc" + to_str(1)
    t := s[1:3]
    s = "zzz" + to_str(2)
    if t != "bc" || s != "zzz2" { return 1 }
    xs := []str{s, t, s}
    s = ""
    if xs[0] + xs[2] != "zzz2zzz2" { return 2 }
    return 0
}

fn param_assign_go(s str) str {
    s = s + "!"
    return s
}

fn check_param_assign() i32 {
    s := "a" + to_str(1)
    if param_assign_go(s) != "a1!" || s != "a1" { return 1 }
    return 0
}

fn alias_str_set(m *Mem, s str) str {
    (*m).lines = []str{}
    return s
}

fn check_alias_str() i32 {
    m := Mem{lines: []str{"a" + to_str(1)}}
    if alias_str_set(&m, m.lines[0]) != "a1" { return 1 }
    return 0
}

fn check_swap() i32 {
    p := Pair{left: fresh(1), right: fresh(2), tag: 0}
    l := clone(p.left)
    p.left = p.right
    p.right = l
    if len(p.left) != 2 || len(p.right) != 1 { return 1 }
    return 0
}

struct StackPush {
    head *Node
}
fn (s *StackPush) push(v i32) void {
    (*s).head = &Node{value: v, next: (*s).head}
}
fn (s *StackPush) pop() i32 {
    v := (*s).head.value
    (*s).head = clone((*s).head.next)
    return v
}

fn check_push() i32 {
    s := &StackPush{head: nil}
    for i := 0; i < 10; i += 1 { s.push(i) }
    if s.pop() != 9 || s.pop() != 8 { return 1 }
    return 0
}

fn check_or_value() i32 {
    m := map[str][]i32{}
    v := m["a"] or |err| {
        w := fresh(3)
        if len(w) == 3 { return 0 }
        return 1
    }
    print(to_str(len(v)))
    return 2
}

fn check_shadow() i32 {
    a := fresh(1)
    {
        a := fresh(2)
        keep(a)
    }
    if len(a) != 1 { return 1 }
    for a := 0; a < 2; a += 1 { }
    keep(a)
    return 0
}

fn (move p Pair) take() i32 {
    return keep(p.left)
}

fn check_move_recv() i32 {
    p := Pair{left: fresh(1), right: fresh(2), tag: 0}
    if p.take() != 1 { return 1 }
    if Pair{left: fresh(4), right: fresh(2), tag: 0}.take() != 4 { return 2 }
    return 0
}

fn check_self_append() i32 {
    a := [][]i32{}
    row := fresh(2)
    for i := 0; i < 30; i += 1 { a = append(a, clone(row)) }
    a[3] = append(a[3], 9)
    s := []str{"a" + to_str(1)}
    for i := 0; i < 10; i += 1 { s = append(s, s[0]) }
    if len(a[3]) != 3 || s[10] != "a1" { return 1 }
    return 0
}

fn check_compound_str() i32 {
    s := ""
    for i := 0; i < 20; i += 1 { s += to_str(i) }
    m := Mem{lines: []str{"q"}}
    m.lines[0] += "w" + to_str(1)
    if len(s) != 30 || m.lines[0] != "qw1" { return 1 }
    return 0
}

fn check_view_walk() i32 {
    p := &Pair{left: fresh(3), right: fresh(2), tag: 1}
    v := (*p).left
    v[0] = 7
    if (*p).left[0] != 7 { return 1 }
    w := (*p).right[1:]
    if w[0] != 1 { return 2 }
    return 0
}

fn check_self() i32 {
    a := fresh(3)
    a = a
    p := &Pair{left: fresh(3), right: fresh(2), tag: 1}
    a = append(a, 1)
    if len(a) != 4 { return 1 }
    return 0
}

fn check_cond_temps() i32 {
    n := 0
    for len(fresh(3)) > n && "a" + to_str(n) != "a9" {
        n += 1
    }
    if n != 3 { return 1 }
    if len("x" + to_str(n)) == 2 || len(fresh(2)) == 9 { n = 4 }
    if n != 4 { return 2 }
    return 0
}

fn exit_args_go() i32 {
    return exit_args_comb(fresh(3), "a" + to_str(1), fail(true) or |err| { return 7 })
}
fn exit_args_comb(move xs []i32, s str, n i32) i32 {
    return len(xs) + len(s) + n
}

fn check_exit_args() i32 {
    if exit_args_go() != 7 { return 1 }
    return 0
}

fn exit_literal_go() !Pair {
    return Pair{left: fresh(3), right: append(fresh(1), fail(true)?), tag: 1}
}

fn check_exit_literal() i32 {
    exit_literal_go() or |err| { return 0 }
    return 1
}

struct PackGeneric[T] {
    value T
}
fn generic_id[T](move x T) T {
    return x
}

fn check_generic() i32 {
    a := generic_id[[]str]([]str{"a" + to_str(1)})
    if a[0] != "a1" || generic_id[i32](3) != 3 { return 1 }
    m := PackGeneric[[]str]{value: a}
    b := m.value
    if b[0] != "a1" { return 2 }
    return 0
}

struct TreeTree {
    kids []TreeTree
    name str
}
fn tree_grow_tree(n i32) TreeTree {
    t := TreeTree{kids: []TreeTree{}, name: "n" + to_str(n)}
    if n > 0 {
        t.kids = append(t.kids, tree_grow_tree(n - 1))
        t.kids = append(t.kids, tree_grow_tree(n - 1))
    }
    return t
}
fn tree_size(t TreeTree) i32 {
    n := 1
    for i := 0; i < len(t.kids); i += 1 { n += tree_size(t.kids[i]) }
    return n
}

fn check_tree() i32 {
    t := tree_grow_tree(4)
    if tree_size(t) != 31 { return 1 }
    c := clone(t)
    t.kids = []TreeTree{}
    if tree_size(c) != 31 || tree_size(t) != 1 { return 2 }
    return 0
}

fn call_match_make() Shape {
    return Shape.Many([]str{"a" + to_str(1), "b"})
}
fn call_match_many(xs []str) i32 {
    return len(xs)
}

fn check_call_match() i32 {
    match call_match_make() {
    case Shape.Many(m) {
        ys := m.items
        if call_match_many(ys) != 2 { return 1 }
        return 0
    }
    else { return 2 }
    }
    return 0
}

fn temp_field_make() Pair {
    return Pair{left: fresh(3), right: fresh(2), tag: 1}
}

fn check_temp_field() i32 {
    v := temp_field_make().left
    w := temp_field_make().right[0]
    if len(v) != 3 || w != 0 || len(temp_field_make().left[1:]) != 2 { return 1 }
    return 0
}

interface KeeperIfaceMove {
    take(move xs []i32) void
    count() i32
}
struct ImplIfaceMove {
    all [][]i32
}
fn (i *ImplIfaceMove) take(move xs []i32) void {
    (*i).all = append((*i).all, xs)
}
fn (i *ImplIfaceMove) count() i32 {
    n := 0
    for j := 0; j < len((*i).all); j += 1 { n += len((*i).all[j]) }
    return n
}

fn check_iface_move() i32 {
    var k KeeperIfaceMove = &ImplIfaceMove{all: [][]i32{}}
    k.take(fresh(2))
    a := fresh(3)
    k.take(a)
    if k.count() != 5 { return 1 }
    return 0
}

fn closures_adder(n i32) fn(i32) i32 {
    return fn(m i32) i32 { return n + m }
}

fn check_closures() i32 {
    a := []str{"x" + to_str(1)}
    p := &Mem{lines: []str{}}
    f := fn(s str) i32 {
        p.put(s + a[0])
        g := closures_adder(p.total() + len(a))
        return g(0)
    }
    if f("q") != 2 || f("r" + to_str(2)) != 3 { return 1 }
    if closures_adder(4)(5) != 9 { return 2 }
    return 0
}

fn chan_shared_send(c chan[str], s str) i32 {
    chan_send(c, s) or |err| { return 0 }
    return 1
}

fn check_chan_shared() i32 {
    c := chan_new[str](4)
    r := taskgroup []i32 {
        spawn chan_shared_send(c, "a" + to_str(1))
        spawn chan_shared_send(c, "b" + to_str(1))
    }
    x := chan_recv(c) or |err| { return 1 }
    if len(x) != 2 || r[0] != 1 { return 2 }
    return 0
}

fn check_chan_types() i32 {
    c := chan_new[Shape](3)
    chan_send(c, Shape.Many([]str{"a" + to_str(1)})) or |err| { return 1 }
    d := chan_new[*Node](1)
    chan_send(d, &Node{value: 1, next: nil}) or |err| { return 1 }
    n := chan_recv(d) or |err| { return 1 }
    if (*n).value != 1 { return 2 }
    return 0
}

fn worker_total(xs []str, n i32) i32 {
    return len(xs) + n
}

fn check_worker() i32 {
    words := []str{"a" + to_str(1), "b" + to_str(2)}
    list := &Node{value: 4, next: nil}
    r := taskgroup []i32 {
        spawn worker_total(clone(words), 1)
        spawn worker_total(words, 2)
        spawn fn() i32 { return (*list).value }()
    }
    if r[0] + r[1] + r[2] != 11 { return 1 }
    return 0
}

fn check_arr_ref() i32 {
    a := [2]i32{1, 2}
    p := &a[1]
    (*p) = 7
    if a[1] != 7 { return 1 }
    a = [2]i32{3, 4}
    if *p != 4 { return 2 }
    return 0
}

fn check_str_loop() i32 {
    parts := []str{}
    for i := 0; i < 5; i += 1 {
        part := "p" + to_str(i)
        if i % 2 == 0 {
            part = part + "!"
        }
        parts = append(parts, part)
        part = ""
    }
    last := parts[4]
    parts = []str{}
    if last != "p4!" { return 1 }
    return 0
}

struct TagStructCopy {
    name str
    n i32
}

fn check_struct_copy() i32 {
    a := TagStructCopy{name: "t" + to_str(1), n: 1}
    b := a
    b.name = b.name + "x"
    a = TagStructCopy{name: b.name, n: 2}
    if a.name != "t1x" || b.n != 1 { return 1 }
    ts := []TagStructCopy{a, b, a}
    c := ts[0]
    ts[0].name = "z"
    if c.name != "t1x" { return 2 }
    return 0
}

fn check_opt_ptr() i32 {
    b := &Pair{left: fresh(2), right: fresh(3), tag: 0}
    c := &Pair{left: fresh(2), right: fresh(3), tag: 0}
    (*b).left = append((*b).left, len((*c).right))
    b = c
    if len((*b).right) != 3 { return 1 }
    return 0
}

fn check_map_struct() i32 {
    m := map[i32]Pair{}
    for i := 0; i < 40; i += 1 { m[i % 5] = Pair{left: fresh(i), right: fresh(1), tag: i} }
    x := m[3] or |err| { return 1 }
    if x.tag != 38 || len(x.left) != 38 { return 2 }
    for i := 0; i < 5; i += 1 { delete(m, i) }
    if len(m) != 0 { return 3 }
    return 0
}

fn check_shadow_continue() i32 {
    a := fresh(1)
    n := 0
    for i := 0; i < 3; i += 1 {
        {
            a := "s"
            i := 7
            if n < 5 {
                n += i
                continue
            }
            print(a)
        }
    }
    keep(a)
    return 0
}

fn check_shadow_move() i32 {
    a := fresh(3)
    for i := 0; i < 2; i += 1 {
        a := fresh(2)
        if i == 0 {
            keep(a)
            continue
        }
    }
    if len(a) != 3 { return 1 }
    return 0
}

struct Kids {
    kids []Kids
    named map[str]Kids
}

struct Label {
    text str
}

interface Texter {
    text_of() str
}

fn (l Label) text_of() str {
    return l.text
}

fn relabel(a Texter, l *Label) str {
    (*l).text = "new" + to_str(1)
    return a.text_of()
}

fn copy_sink(s Sink) Sink {
    return clone(s)
}

fn copy_fn(f fn() i32) fn() i32 {
    return clone(f)
}

fn nested_len(m map[str]map[str][]i32) !i32 {
    v := m["a"]?["b"]?
    return len(v)
}

fn longest(a []str, b []str) i32 {
    best := a
    if len(b) > len(a) { best = b }
    return len(best)
}

fn push_last(list *Node, value i32) void {
    cur := list
    for (*cur).next != nil { cur = (*cur).next }
    (*cur).next = &Node{value: value, next: nil}
}

fn total_by_value(m Mem) i32 {
    var s Sink = &m
    return s.total()
}

fn check_borrowed_copies() i32 {
    m := Mem{lines: []str{"a" + to_str(1)}}
    s := copy_sink(&m)
    s.put("b")
    if s.total() != 2 || total_by_value(m) != 1 { return 1 }
    a := fresh(3)
    f := copy_fn(fn() i32 { return len(a) })
    if f() != 3 || len(a) != 3 { return 2 }
    l := Label{text: "old" + to_str(2)}
    if relabel(l, &l) != "old2" || l.text != "new1" { return 3 }
    return 0
}

fn check_race_owned() i32 {
    a := race []i32 {
        spawn fresh(2)
        spawn fresh(2)
    }
    if len(a) != 2 { return 1 }
    return 0
}

fn check_views_of_two() i32 {
    if longest([]str{"a"}, []str{"b", "c"}) != 2 { return 1 }
    n := nested_len(map[str]map[str][]i32{"a": map[str][]i32{"b": fresh(2)}}) or |err| { return 2 }
    if n != 2 { return 3 }
    list := &Node{value: 1, next: nil}
    push_last(list, 2)
    push_last(list, 3)
    if (*(*(*list).next).next).value != 3 { return 4 }
    p := Pair{left: fresh(1), right: fresh(1), tag: 0}
    q := &p
    (*q).left = append((*q).left, 4)
    if len(p.left) != 2 { return 5 }
    return 0
}

fn check_deep_containers() i32 {
    k := Kids{kids: []Kids{}, named: map[str]Kids{}}
    for i := 0; i < 100000; i += 1 {
        if i % 2 == 0 {
            k = Kids{kids: []Kids{k}, named: map[str]Kids{}}
        } else {
            k = Kids{kids: []Kids{}, named: map[str]Kids{"k": k}}
        }
    }
    c := clone(k)
    if len(c.named) != 1 { return 1 }
    return 0
}

enum Tree {
    Leaf
    Branch {
        value i32
        left *Tree
        right *Tree
    }
}

fn tree_put(t *Tree, value i32) void {
    match *t {
    case Tree.Leaf {
        leaf := Tree.Leaf
        (*t) = Tree.Branch{value: value, left: &leaf, right: tree_leaf()}
    }
    case Tree.Branch(b) {
        if value < b.value {
            b.left = tree_insert(b.left, value)
        } else {
            b.right = tree_insert(b.right, value)
        }
    }
    }
}

fn tree_leaf() *Tree {
    leaf := Tree.Leaf
    return &leaf
}

fn tree_insert(move t *Tree, value i32) *Tree {
    tree_put(t, value)
    return t
}

fn tree_total(t *Tree) i32 {
    match *t {
    case Tree.Leaf { return 0 }
    case Tree.Branch(b) { return b.value + tree_total(b.left) + tree_total(b.right) }
    }
}

fn group(words []str) map[i32][]str {
    groups := map[i32][]str{}
    for i := 0; i < len(words); i += 1 {
        size := len(words[i])
        if !has(groups, size) { groups[size] = []str{} }
        groups[size] = append(groups[size] or |err| { return groups }, words[i])
    }
    return groups
}

fn append_failing(m map[str][]i32) !i32 {
    m["a"] = append_all(m["a"]?, fail(true)?)
    return 1
}

fn append_all(move xs []i32, value i32) []i32 {
    return append(xs, value)
}

fn try_append(m map[str][]i32) i32 {
    return append_failing(m) or |err| { return 0 }
}

fn rename_mem(m *Mem, text str) str {
    (*m).lines = []str{"new" + to_str(1)}
    return text
}

fn view_text(b *Box2) str {
    v := (*b).pair
    name := (*b).name
    (*b).name = "x"
    if v.tag == 1 { return name }
    return ""
}

fn view_line(all []Mem) str {
    v := all[0]
    return rename_mem(&all[0], v.lines[0])
}

fn check_replace_parts() i32 {
    t := tree_leaf()
    for i := 0; i < 20; i += 1 { tree_put(t, (i * 7) % 20) }
    if tree_total(t) != 190 { return 1 }
    groups := group([]str{"a", "bb", "c", "dd", "e"})
    one := groups[1] or |err| { return 2 }
    if len(one) != 3 || one[2] != "e" { return 3 }
    m := map[str][]i32{"a": fresh(3)}
    if try_append(m) != 0 { return 4 }
    v := m["a"] or |err| { return 5 }
    if len(v) != 3 { return 6 }
    s := Shape.Many([]str{"a"})
    match s {
    case Shape.Many(many) {
        many.items = append(many.items, "b")
        if len(many.items) != 2 { return 7 }
    }
    else { return 8 }
    }
    match s {
    case Shape.Many(many) { if many.items[1] != "b" { return 9 } }
    else { return 10 }
    }
    if view_line([]Mem{Mem{lines: []str{"old" + to_str(2)}}}) != "old2" { return 11 }
    b := Box2{pair: Pair{left: fresh(1), right: fresh(1), tag: 1}, name: "n" + to_str(1)}
    if view_text(&b) != "n1" { return 12 }
    mem := Mem{lines: []str{"a"}}
    p := &mem
    var sink Sink = p
    if sink.total() != 1 || len(mem.lines) != 1 { return 13 }
    return 0
}

fn main() i32 {
    if check_replace_parts() != 0 {
        print("replace_parts failed\n")
        return 1
    }
    if check_borrowed_copies() != 0 {
        print("borrowed_copies failed\n")
        return 1
    }
    if check_race_owned() != 0 {
        print("race_owned failed\n")
        return 1
    }
    if check_views_of_two() != 0 {
        print("views_of_two failed\n")
        return 1
    }
    if check_deep_containers() != 0 {
        print("deep_containers failed\n")
        return 1
    }
    if check_values() != 0 {
        print("values failed\n")
        return 1
    }
    if check_basic() != 0 {
        print("basic failed\n")
        return 1
    }
    if check_reassign() != 0 {
        print("reassign failed\n")
        return 1
    }
    if check_exit_mid() != 0 {
        print("exit_mid failed\n")
        return 1
    }
    if check_break() != 0 {
        print("break failed\n")
        return 1
    }
    if check_match_move() != 0 {
        print("match_move failed\n")
        return 1
    }
    if check_closure() != 0 {
        print("closure failed\n")
        return 1
    }
    if check_iface() != 0 {
        print("iface failed\n")
        return 1
    }
    if check_ref() != 0 {
        print("ref failed\n")
        return 1
    }
    if check_list() != 0 {
        print("list failed\n")
        return 1
    }
    if check_chan() != 0 {
        print("chan failed\n")
        return 1
    }
    if check_tasks() != 0 {
        print("tasks failed\n")
        return 1
    }
    if check_race() != 0 {
        print("race failed\n")
        return 1
    }
    if check_maps() != 0 {
        print("maps failed\n")
        return 1
    }
    if check_arrays() != 0 {
        print("arrays failed\n")
        return 1
    }
    if check_nested() != 0 {
        print("nested failed\n")
        return 1
    }
    if check_strings() != 0 {
        print("strings failed\n")
        return 1
    }
    if check_param_assign() != 0 {
        print("param_assign failed\n")
        return 1
    }
    if check_alias_str() != 0 {
        print("alias_str failed\n")
        return 1
    }
    if check_swap() != 0 {
        print("swap failed\n")
        return 1
    }
    if check_push() != 0 {
        print("push failed\n")
        return 1
    }
    if check_or_value() != 0 {
        print("or_value failed\n")
        return 1
    }
    if check_shadow() != 0 {
        print("shadow failed\n")
        return 1
    }
    if check_move_recv() != 0 {
        print("move_recv failed\n")
        return 1
    }
    if check_self_append() != 0 {
        print("self_append failed\n")
        return 1
    }
    if check_compound_str() != 0 {
        print("compound_str failed\n")
        return 1
    }
    if check_view_walk() != 0 {
        print("view_walk failed\n")
        return 1
    }
    if check_self() != 0 {
        print("self failed\n")
        return 1
    }
    if check_cond_temps() != 0 {
        print("cond_temps failed\n")
        return 1
    }
    if check_exit_args() != 0 {
        print("exit_args failed\n")
        return 1
    }
    if check_exit_literal() != 0 {
        print("exit_literal failed\n")
        return 1
    }
    if check_generic() != 0 {
        print("generic failed\n")
        return 1
    }
    if check_tree() != 0 {
        print("tree failed\n")
        return 1
    }
    if check_call_match() != 0 {
        print("call_match failed\n")
        return 1
    }
    if check_temp_field() != 0 {
        print("temp_field failed\n")
        return 1
    }
    if check_iface_move() != 0 {
        print("iface_move failed\n")
        return 1
    }
    if check_closures() != 0 {
        print("closures failed\n")
        return 1
    }
    if check_chan_shared() != 0 {
        print("chan_shared failed\n")
        return 1
    }
    if check_chan_types() != 0 {
        print("chan_types failed\n")
        return 1
    }
    if check_worker() != 0 {
        print("worker failed\n")
        return 1
    }
    if check_arr_ref() != 0 {
        print("arr_ref failed\n")
        return 1
    }
    if check_str_loop() != 0 {
        print("str_loop failed\n")
        return 1
    }
    if check_struct_copy() != 0 {
        print("struct_copy failed\n")
        return 1
    }
    if check_opt_ptr() != 0 {
        print("opt_ptr failed\n")
        return 1
    }
    if check_map_struct() != 0 {
        print("map_struct failed\n")
        return 1
    }
    if check_shadow_continue() != 0 {
        print("shadow_continue failed\n")
        return 1
    }
    if check_shadow_move() != 0 {
        print("shadow_move failed\n")
        return 1
    }
    return 0
}
