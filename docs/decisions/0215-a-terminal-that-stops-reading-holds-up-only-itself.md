# 0215 — A terminal that stops reading its input holds up only itself

- Status: Accepted
- Date: 2026-12-07
- Decided by: no product choice. Input still reaches each terminal whole and
  in order. This stops one terminal from freezing the others, and changes
  nothing a person does.
- Amends:
  - ADR 0036. A local or controlled write checked takeover authority under
    the registry's takeover lock and, for controlled input, held it across the
    write. Now each session's input order holds the check and the write
    together, and installing a takeover takes that same order.
  - ADR 0212. A write the terminal host acknowledged can now be one it is
    still finishing. ADR 0212 already keeps an acknowledged write the
    terminal never drew, which is exactly what such a write is until the
    program reads it.

## Context

On 2026-12-07, about one to three minutes after most of Queen's
compactions, the terminal host answered a burst of requests the API had
already dropped at its ten-second timeout. The host logged them as
"terminal host rejected connection … Broken pipe". Around one of them, the
host logged nothing at all for about a minute, though its log normally
carries a hook line from some worker every few seconds.

In the code:

- Every write took the registry-wide write-audit lock and held it across the
  write to the terminal. That write was a blocking `write_all` on the
  caller's thread.
- Every native interview report from Claude's hooks took the same lock to
  order itself against that session's writes.
- A controlled write also held the registry-wide takeover lock across the
  write.

Measured on this Hive's kernel, with a throwaway pseudo-terminal:

- A terminal takes 17 to 20 KB that its program has not read. Then a write
  blocks.
- A blocked write does not end when the program dies. Closing the other end
  does not wake it, so it waits for good.
- Discarding the terminal's unread input from its own end (`tcflush`) lets
  the blocked write finish.

So one program that stopped reading its input, as Claude does while it
compacts, could block a write in the kernel. Every write and every hook
report on every other session then waited behind it. A test showed it: with
one terminal flooded and unread, a write to a second terminal, a hook report
from it and a read of the write audit all waited until the first was killed.

## Decision

1. **Each session orders only its own input.** A session's input order is a
   lock of its own. It orders that session's writes, takeover installs and
   native interview reports against each other, and against nothing on any
   other session. It is taken first, before any registry lock. The write
   audit, the takeover map and the interview capture are each locked only
   long enough to read or append, never across a write.
2. **Each session's writer is its own thread.** The thread owns the
   terminal's writing end. A caller hands it one write and waits at most two
   seconds. A terminal that is reading takes input in microseconds, and two
   seconds sits well inside the API's ten-second request timeout.
3. **A write still going after two seconds is acknowledged, and its writer
   finishes it.** The bytes are committed. The writer writes the rest, whole
   and in order, when the program reads again. Nothing is cut short, and the
   host logs a warning naming the session and the byte count.
4. **One write is in flight at a time.** Input that arrives while a write is
   still being finished is refused, with none of it written. The host answers
   it with its own code, `terminal_input_pending`, so a caller can tell it
   from a failed write, which may have been partial. Sending it again later
   cannot duplicate it.
5. **A stop releases a write the stopped program will never read.** After
   killing the program, a stop opens the terminal's own end without taking it
   as a controlling terminal and discards its unread input until the write
   completes, at most 50 times, waiting up to 20 ms after each. A stop never
   waits on the input guard itself.

## Consequences

- Owned and bounded: one writer thread per session, holding at most one
  write. It ends when the session drops its input. The release is bounded at
  50 discards; one that does not free the writer logs a warning.
- No protocol change. The new code is a string in the existing error answer.
  The worker engine build changes, so it takes effect after the worker engine
  update.
- The API treats `terminal_input_pending` as a refused write for now. What
  the API does about a write the host is still finishing, and with this code,
  belongs to the stuck-prompt work that follows ADR 0212.
- A program that dies by itself while a write waits keeps its writer blocked
  until Swarm stops that session. Nothing else waits on it meanwhile: later
  input to it is refused at once.
- Windows has no terminal end to open, so a stop there cannot release a
  blocked writer. Hives run Linux.

## Not proven

The test proves the isolation, the bound and the release on a real
pseudo-terminal. It does not prove that this lock caused the bursts seen
after Queen's compactions. The next compaction after a Hive takes the new
worker engine build shows whether they are gone.
