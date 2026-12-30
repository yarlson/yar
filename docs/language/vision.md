# What Yar wants to be

Yar is a small compiled language for servers and command-line tools. If you open a Yar
program you've never seen before, you should be able to read it and know what it does.

It should also be pleasant to work with. Every real program ends up needing tests,
replaceable services, cancellation, and serialization, and libraries tend to make those
heavier than they need to be, so in Yar they're part of the language.

## Principles

1. **Readable over clever.** Nobody should have to decode syntax.
2. **Explicit over magical.** You can see every place where control flow, an error, or
   a change of state can happen.
3. **Small.** Every feature costs work in the parser, the checker, the code generator,
   the error messages, and the tests, and it interacts with all the features that are
   already there. It has to earn its place.
4. **Strict where it helps.** A stricter rule is worth it when it prevents mistakes or
   makes code easier to understand.
5. **Honest shortcuts.** A short form is fine as long as it means exactly the same as a
   longer form you already know, and the error messages stay clear.
6. **Errors are values.** They travel through the normal flow of the program and are
   never thrown.
7. **One language.** A feature can be good on its own and still not fit with the rest.
   If so, it waits or gets rejected.
8. **A simple compiler.** If a nice feature makes the compiler much more complex, it
   needs a very good reason.

## What it doesn't want to be

Yar isn't trying to have every feature, and it isn't a place to experiment with type
systems. It won't get exceptions, hidden conversions, or macros; the compiler provides a
fixed set of derives instead. And where there's a common thing to do, there should be
one good way to do it, not several equal ones.

## Types

Types should be easy to understand and possible to check by looking in one place. Yar
infers a type only where it's obvious and asks you to write it where it matters. Type
features that are hard to teach, or hard to explain in an error message, stay out.

## Before a feature is accepted

Each step of the language adds at most one large feature for data and one for control
flow, and neither is accepted without written rules, a look at how it interacts with
everything else, tests, and documentation.

A feature fits Yar when it's easy to explain, easy to read, boring in a good way,
possible to build without heroics, and consistent with the rest.
