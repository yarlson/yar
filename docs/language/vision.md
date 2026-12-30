# What Yar wants to be

Yar is a small compiled language for servers and command-line tools. You should be
able to read a Yar program that you have never seen and know what it does.

It should also be pleasant to use. Tests, replaceable services, cancellation, and
serialization are part of the language, because every real program needs them, and
libraries make them heavier than they should be.

## Principles

1. **Readable over clever.** You should not have to decode syntax.
2. **Explicit over magical.** You can see every place where control flow, an
   error, or a change of state can happen.
3. **Small.** Each feature costs work in the parser, the checker, the code
   generator, the error messages, and the tests, and it interacts with all the
   others. A feature must earn its place.
4. **Strict where it helps.** A stricter rule is good when it prevents mistakes or
   makes code easier to understand.
5. **Honest shortcuts.** A short form is fine when it means exactly the same as a
   longer form that you already know, and the error messages stay clear.
6. **Errors are values.** They follow the normal flow of the program and are never
   thrown.
7. **One language.** A feature that is good alone but does not fit with the rest is
   rejected or waits.
8. **A simple compiler.** A nice feature that makes the compiler much more complex
   must justify that.

## What it does not want to be

- a language with every feature
- a place for experiments with types
- a language with macros; the compiler owns a fixed set of derives
- a language with exceptions or hidden conversions
- a language with several equal ways to do a common thing

## Types

Types should be easy to understand and easy to check in one place. Yar infers a
type only where it is obvious, and asks you to write it where it matters. It
resists type features that are hard to teach or hard to explain in an error
message.

## Before a feature is accepted

Each step of the language adds at most one large feature for data and one for
control flow. No large feature is accepted without written rules, a look at how it
interacts with the others, tests, and documentation.

A feature fits Yar when it is easy to explain, easy to read, boring in a good way,
possible to build without heroics, and consistent with the rest.
