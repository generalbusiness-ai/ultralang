# RFD0085 - Values and editions in a shared world

- Date — 2026-12-27
- Follows [RFD0080](RFD0080-worlds-made-of-actors.md)

## A picture and a second definition of shade

Two people should be able to build a lamp and a curtain independently.
Both can have a setting called `shade`. A picture of the lamp belongs on
the wall even if somebody later renames the type or adds a credit field.

A setting belongs to a published part. Its identity is the author's
permanent actor number, the verb and the field name. An edition records
its own source, hooks and field descriptions. Fitting an edition makes an
explicit choice. Publishing another one leaves existing installations
alone. A refit of the same family keeps the receiver's facts. A switch to
another author's implementation must never give it those facts.

Short names work in the usual case. `fit lamp with glow by Una` names
the author. Without a qualifier, prefer the builder's own part and use
a unique public part otherwise. Reject a direct fit that gives two verbs
the same field on one object. A later model change can introduce that
collision remotely. Keep both values and use `verb.field` to choose,
so a follower cannot veto another builder's work.

## A value carries its type

A value carries a type number, an edition and content. The four scalar
codecs have fixed numbers −1 (text), −2 (colour), −3 (number) and −4
(object), all at edition 1. These numbers are part of the storage contract. The order of
a compiler enum and the spelling of a display name have no bearing on
the format. Positive numbers refer to ordinary persistent actor IDs.

`define picture with alt:text=untitled,width:number=0` makes a type actor.
Each definition freezes a description. A derived record can adopt another
record's fields. Additional fields require defaults. Values are immutable
records of scalar fields. Their JSON form is checked and ordered by the
stored description. A part can pin a particular type as `#ID.EDITION`.
Old editions remain readable even if the type is renamed or extended.
Tools receive the record and the type identity. A text client can always
read the record, including its description.

This first codec deliberately bounds nesting. A picture record can hold
a description, dimensions and a reference to content. Uploading media,
storing the large bytes and teaching clients to display them are separate
steps. The design keeps media bytes out of per-turn mail and save files.

## What has to survive

A state image must carry the type descriptions before it reads values.
It needs the public editions, the distinct editions still installed,
and the typed local decisions of each object. Rebuilding an inherited
view uses those immutable definitions. Recompiling or calling a program
is unnecessary until a participant or the clock actually invokes it.
