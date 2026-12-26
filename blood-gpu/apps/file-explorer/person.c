// The home of whoever runs this, from the user database. $HOME can say anything.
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
