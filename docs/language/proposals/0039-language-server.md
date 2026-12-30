# Proposal: Language Server

Status: accepted

Implementation: implemented

## 1. Summary

`yar lsp` serves an editor through the Language Server Protocol.

## 2. Motivation

An editor could color Yar code but knew nothing about it. A user had to leave
the editor to see an error, a type, or a declaration.

## 3. Semantics

The server analyzes the package of each open file with its unsaved text. The
errors are those of `yar check`. A package other than `main` needs no `main`
function here.

Names resolve on the syntax tree of the source, not on the lowered program, so
positions and spellings match the file. The checker supplies the type in front
of a field or a method. Every stage runs even after an error, because the types
are most useful in code that is not finished. The later stages expect valid
input, so a panic in them is caught and costs only the types.

For a completion, the server puts a placeholder name at the cursor and analyzes
the package again.

A burst of edits is analyzed once, after the last one.

## 4. Alternatives

- Resolve names in the external grammars. They have no types and no packages.
- Keep the last valid analysis. Its positions are wrong after an edit.

## 5. Limits

- Each edit analyzes the whole package and its imports again.
- The body of a generic function has no types until the program uses the
  function.
- The server has no formatting or renaming, and it cannot open the source of the
  standard library.
