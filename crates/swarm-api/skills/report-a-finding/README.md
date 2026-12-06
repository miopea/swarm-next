# Reporting a finding: the cases behind the rules

## A claim carries its instrument

No "verified" label lets a reader re-run anything; an identifier does. It
costs almost nothing, because you already ran the thing. A claim that needs an
identifier cannot be written from habit, and an inference is a claim written
from habit. In a paragraph where the measured claims carry ids, the bare
sentence stands out as the inference it is.

## The axes are separate

Saying which role you measured from is not enough on its own. A session that
disclosed its role correctly still reported a missing tool wrongly, because its
launch had hidden it.

## A zero needs a negative control

One probe returned zero because it searched for `"name":"` in output that
wrote `"name": "`, and that zero looked exactly like an empty server.

## A narrow failure is not a category

One worker reported that a setting could not be written after two commands
failed; a third command was the write path. Another reported a history
unreadable remotely; a tool that read its database directly worked over the
same connection.

## When another session sees what you cannot

Two sessions on one machine can see different surfaces and both be right.
