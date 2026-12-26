// The event that the Dock, scripts and logging out send. A second process gets it, so nothing else has to quit.
#include "harness.h"
#include <spawn.h>
#include <sys/wait.h>
#include <unistd.h>

extern char **environ;

// An app with two windows that says no the first time, and has something to write before it ends the second time.
static uint64_t g_second;
static int app(const char *file) {
    start();
    g_second = open_window();
    HostEvent some[64];
    bool refused = false;
    puts("ready");
    fflush(stdout);
    for (int turn = 0; turn < 1000; turn++) {
        uint64_t n = blood_ui_poll(g_host, 20u, some, 64u);
        for (uint64_t i = 0u; i < n; i++) {
            if (some[i].kind != GOT_QUIT || some[i].mods != UI_QUIT_APP) continue;
            // Its loop goes on while the event waits.
            for (int more = 0; more < 5; more++) (void)blood_ui_poll(g_host, 20u, some, 64u);
            if (!refused) {
                refused = blood_ui_refuse_quit() == 1u && blood_ui_refuse_quit() == 0u;
                break;  // The other window heard of the same quit.
            }
            FILE *kept = fopen(file, "w");
            fputs("draft", kept);
            fclose(kept);
            return 7;  // main closes the windows.
        }
    }
    return 1;
}

int main(int argc, char **argv) {
    @autoreleasepool {
        if (argc > 1) {
            int code = app(argv[1]);
            blood_ui_close(g_host);
            blood_ui_close(g_second);
            usleep(200000);  // The answer is there before the process ends.
            return code;
        }
        char file[] = "/tmp/ui_quitting.XXXXXX";
        CHECK(close(mkstemp(file)) == 0);
        int out[2];
        CHECK(pipe(out) == 0);
        posix_spawn_file_actions_t actions;
        posix_spawn_file_actions_init(&actions);
        posix_spawn_file_actions_adddup2(&actions, out[1], 1);
        pid_t pid = 0;
        CHECK(posix_spawn(&pid, argv[0], &actions, NULL, (char *[]){ argv[0], file, NULL }, environ) == 0);
        char ready = 0;
        CHECK(read(out[0], &ready, 1u) == 1 && ready == 'r');

        NSError *error = nil;
        NSAppleEventDescriptor *(^ask)(NSError **) = ^(NSError **why) {
            NSAppleEventDescriptor *quit = [NSAppleEventDescriptor
                appleEventWithEventClass:kCoreEventClass eventID:kAEQuitApplication
                        targetDescriptor:[NSAppleEventDescriptor descriptorWithProcessIdentifier:pid]
                                returnID:kAutoGenerateReturnID transactionID:kAnyTransactionID];
            return [quit sendEventWithOptions:NSAppleEventSendWaitForReply timeout:20.0 error:why];
        };
        NSAppleEventDescriptor *no = ask(&error);
        CHECK([no paramDescriptorForKeyword:keyErrorNumber].int32Value == userCanceledErr || error.code == userCanceledErr,
              "%s", error.description.UTF8String);
        CHECK(kill(pid, 0) == 0);
        error = nil;
        NSAppleEventDescriptor *reply = ask(&error);
        int status = 0;
        CHECK(waitpid(pid, &status, 0) == pid);
        char kept[8] = { 0 };
        FILE *f = fopen(file, "r");
        (void)fread(kept, 1u, 7u, f);
        fclose(f);
        unlink(file);
        CHECK(reply && !error, "%s", error.description.UTF8String);
        CHECK([reply paramDescriptorForKeyword:keyErrorNumber].int32Value == 0);
        CHECK(WIFEXITED(status) && WEXITSTATUS(status) == 7, "%d", status);
        CHECK(strcmp(kept, "draft") == 0);
        puts("ok");
    }
    return 0;
}
