# RFD0084 - Serving slow readers

- Status — Implemented on the three native proof targets
- Date — 2026-12-27
- Related work — [avatars](RFD0083-avatars-as-the-interface.md), [worlds](RFD0080-worlds-made-of-actors.md)

A world must keep running when somebody suspends a terminal. In the
two-client trial, an unread terminal pipe stopped a second player after
1,058 broadcasts. Closing the output alone could end the whole server.

## A queue per controller

Every stream owns up to 128 KiB of pending output, including newlines.
A send on an empty queue tries to write immediately. A short write leaves
the exact remaining bytes at the front. The poll set watches for space
only while there are bytes to send. A duplex socket has one combined
interest mask. Linux removes a zero mask with EPOLL_CTL_DEL because
hangups still arrive when a registered descriptor has no selected events.

A queue that cannot hold another complete line, a failed write, or a
failed read retires just that connection. Input EOF stops subscription
and lets an already queued response drain. The host owns the descriptors.
The avatar and its notice ring survive detachment. A reconnecting agent
can check its private receipt before retrying an uncertain request.

## A scoped write

Readiness can change between polling and writing. Setting O_NONBLOCK
permanently can change a terminal shared with the parent shell. The native
primitive `io_try_write fd bytes` borrows the output file description
exclusively for one call. It saves its flags, enables nonblocking I/O,
uses the existing byte writer, and restores the flags, including after
a partial write. It returns a count, −2 for would-block with no progress,
or −1 on failure. This is for pipes, terminals and sockets. Regular
file I/O can still block on storage.

Darwin saves and restores F_NOSIGPIPE using F_GETNOSIGPIPE and
F_SETNOSIGPIPE. A socket option alone cannot protect a terminal pipe.
Linux follows the native networking runtime's existing SIGPIPE policy.
The interpreter and targets without the native stream implementation
report failure. This operation requires the I/O effect.

The transport tests cover queue ownership after frame reuse, overflow
and a failed output. The process trial pairs MCP with an unread terminal
for 4,000 broadcasts and separately closes one reader while leaving its
input open. The other client continues in both cases.
