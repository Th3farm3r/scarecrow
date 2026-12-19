//! Linux's own call for a thread's priority.

/// Makes the calling thread give way to the other programs of the computer:
/// its nice value becomes 10. A failure leaves it as it was.
pub fn lower_thread_priority() {
    // SAFETY: gettid has no arguments and cannot fail. setpriority with the
    // calling thread's own ID changes only that thread's nice value.
    unsafe {
        let thread = libc::gettid();
        libc::setpriority(libc::PRIO_PROCESS, thread as libc::id_t, 10);
    }
}
