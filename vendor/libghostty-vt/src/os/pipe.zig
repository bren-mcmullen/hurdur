const std = @import("std");
const builtin = @import("builtin");
const posix = std.posix;
const compat_fd = @import("../lib/compat/fd.zig");

pub fn pipe() ![2]posix.fd_t {
    switch (builtin.os.tag) {
        else => return compat_fd.pipe2(.{ .CLOEXEC = true }),
    }
}
