// What the system itself says about whoever runs this. The home is from the user database: $HOME can say anything.
#include <pwd.h>
#include <stdint.h>
#include <string.h>
#include <unistd.h>

// Copies the path if it fits. Returns its length, or 0 when nobody knows.
uint64_t file_explorer_home(uint8_t *out, uint64_t cap) {
    char room[4096];
    struct passwd entry, *found = NULL;
    if (getpwuid_r(getuid(), &entry, room, sizeof room, &found) != 0 || !found || !found->pw_dir) return 0;
    uint64_t len = strlen(found->pw_dir);
    if (len <= cap) memcpy(out, found->pw_dir, len);
    return len;
}

// The folder for temporary files that macOS gives this person. $TMPDIR can say anything. Works as the one above.
uint64_t file_explorer_temporary(uint8_t *out, uint64_t cap) {
    char path[1024];
    uint64_t len = confstr(_CS_DARWIN_USER_TEMP_DIR, path, sizeof path);
    if (len < 2 || len > sizeof path) return 0;
    len -= 1;
    if (len <= cap) memcpy(out, path, len);
    return len;
}
