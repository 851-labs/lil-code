// Append one entry per verified public GitHub release. Keep older download URLs alive.
export type MacRelease = Readonly<{
  version: string
  build: number
  size: number
  sha256: string
}>

export const macReleases: readonly MacRelease[] = [
  {
    version: '0.1.0',
    build: 8,
    size: 18_232_924,
    sha256: '33077edd698892ebca8e89edacbff171806e64b3eaa251b7760b628cbacfff04',
  },
  {
    version: '0.2.0',
    build: 9,
    size: 19_706_688,
    sha256: '2c799333da55c2e58eee787edd774586b08deae9f617a956abdd60ea9f615e13',
  },
]

// Advance separately, only after verifying the image at its public URL.
export type SignedFeed = Pick<MacRelease, 'build' | 'size' | 'sha256'>
export const signedFeed: SignedFeed | null = {
  build: 9,
  size: 1_487,
  sha256: '47697d2c0ccad85e8beed0565f5e30668cfde629ea66e8b1aacc3f99c40358da',
}

export const previewPrefix = '/updates/macos/preview/'
// Builds up to 9 shipped as Lil Code. Signed feeds and immutable releases contain those file names.
export const imageName = (release: MacRelease) =>
  `${release.build > 9 ? 'Miso' : 'Lil-Code'}-${release.version}-${release.build}-arm64.dmg`
export const imagePath = (release: MacRelease) =>
  `${previewPrefix}downloads/${release.sha256}/${imageName(release)}`
