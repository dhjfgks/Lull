// External observer: retain only target window presence, focus and worker presence.
#import <AppKit/AppKit.h>
#import <libproc.h>
#include <unistd.h>
#include <time.h>

static int worker(pid_t pid) {
    uint64_t ids[512];
    int n = proc_pidinfo(pid, PROC_PIDLISTTHREADS, 0, ids, sizeof(ids));
    if (n <= 0 || n == sizeof(ids)) return -1;
    int failed = 0;
    for (int i = 0; i < n / (int)sizeof(ids[0]); i++) {
        struct proc_threadinfo t = {0};
        int got = proc_pidinfo(pid, PROC_PIDTHREADINFO, ids[i], &t, sizeof(t));
        if (got != sizeof(t)) { failed = -1; continue; }
        if (!strcmp(t.pth_name, "lull-sampler")) return 1;
    }
    return failed;
}
int main(int argc, char **argv) {
    if (argc != 3) return 1;
    pid_t pid = atoi(argv[1]);
    int count = atoi(argv[2]);
    if (pid <= 0 || count <= 0) return 1;
    puts("epoch,pid,onscreen,front,sampler");
    for(int i=0;i<count;i++) {
        @autoreleasepool {
            if (kill(pid, 0)) return 2;
            NSArray *windows = CFBridgingRelease(CGWindowListCopyWindowInfo(
                kCGWindowListOptionOnScreenOnly,kCGNullWindowID));
            int visible = windows ? 0 : -1;
            for (NSDictionary *w in windows) {
                if ([w[(id)kCGWindowOwnerPID] intValue] == pid &&
                    [w[(id)kCGWindowLayer] intValue] == 0) visible=1;
            }
            int front = NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier == pid;
            printf("%ld,%d,%d,%d,%d\n", (long)time(NULL),pid,visible,front,worker(pid));
            fflush(stdout);
        }
        if (i+1<count) sleep(60);
    }
}
