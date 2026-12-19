// Append one entry per verified public GitHub release. Keep older download URLs alive.
export type MacRelease = Readonly<{
  version: string
  build: number
  size: number
  sha256: string
}>

export const macReleases: readonly MacRelease[] = []

// Advance separately, only after verifying the image at its public URL.
export type SignedFeed = Pick<MacRelease, 'build' | 'size' | 'sha256'>
export const signedFeed: SignedFeed | null = null

export const previewPrefix = '/updates/macos/preview/'
export const imageName = (release: MacRelease) =>
  `Lil-Code-${release.version}-${release.build}-arm64.dmg`
export const imagePath = (release: MacRelease) =>
  `${previewPrefix}downloads/${release.sha256}/${imageName(release)}`
