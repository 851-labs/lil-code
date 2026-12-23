import CryptoKit
import Foundation
import Security

/// Insertion is atomic and returns false when another window or app won
/// the race. An inaccessible secret must never look like a missing item.
package protocol ServiceCredentialsStore: Sendable {
    func load(key: String) throws -> Data?
    func insert(_ data: Data, key: String) throws -> Bool
    func replace(_ data: Data, key: String) throws
}

package struct KeychainServiceCredentials: ServiceCredentialsStore {
    let service: String
    private let loginOnly: Bool

    package init(loginOnly: Bool = false) {
        service = LocalInstallation.current.keychainService
        self.loginOnly = loginOnly
    }

    // Use the local login Keychain. Ad hoc builds have no application
    // identifier entitlement for the data-protection Keychain.
    private func query(_ key: String) -> [CFString: Any] {
        var fields: [CFString: Any] = [
            kSecClass: kSecClassGenericPassword,
            kSecAttrService: service,
            kSecAttrAccount: key,
        ]
        if loginOnly { fields[kSecUseDataProtectionKeychain] = false }
        return fields
    }

    package func load(key: String) throws -> Data? {
        var fields = query(key)
        fields[kSecReturnData] = true
        fields[kSecMatchLimit] = kSecMatchLimitOne
        var value: CFTypeRef?
        let status = SecItemCopyMatching(fields as CFDictionary, &value)
        if status == errSecItemNotFound { return nil }
        guard status == errSecSuccess, let data = value as? Data else { throw ServiceFailure.credentials }
        return data
    }

    package func insert(_ data: Data, key: String) throws -> Bool {
        var fields = query(key)
        fields[kSecValueData] = data
        let status = SecItemAdd(fields as CFDictionary, nil)
        if status == errSecDuplicateItem { return false }
        guard status == errSecSuccess else { throw ServiceFailure.credentials }
        return true
    }

    package func replace(_ data: Data, key: String) throws {
        let status = SecItemUpdate(query(key) as CFDictionary, [kSecValueData: data] as CFDictionary)
        guard status == errSecSuccess else { throw ServiceFailure.credentials }
    }
}

struct ServiceProfile: Sendable {
    let url: URL
    let store: any ServiceCredentialsStore

    private var key: String { SHA256.hash(data: Data(url.path.utf8)).hex }
    private var identityKey: String { "device-" + key }

    struct Credentials: Codable {
        let controlKey: String
        let passphrase: String?
    }

    /// Do not claim an existing registration when the original Keychain
    /// entry has gone missing. Rust checks the private directory and locks.
    func load(allowCreation: Bool = false) throws -> Credentials {
        do {
            var data = try store.load(key: key)
            if allowCreation {
                let known = try store.load(key: identityKey) != nil
                let exists = FileManager.default.fileExists(atPath: url.path)
                let populated = try exists && !FileManager.default.contentsOfDirectory(atPath: url.path).isEmpty
                // Never use a saved passphrase to replace a deleted profile.
                if known && !populated { throw ServiceFailure.changed }
                if data == nil {
                    if !known && !populated {
                        let fresh = try Credentials(controlKey: randomSecret(), passphrase: randomSecret())
                        let encoded = try JSONEncoder().encode(fresh)
                        if try store.insert(encoded, key: key) { data = encoded }
                    }
                    if data == nil { data = try store.load(key: key) }
                }
            }
            guard let data, let pair = try? JSONDecoder().decode(Credentials.self, from: data),
                let passphrase = pair.passphrase, pair.controlKey != passphrase,
                validSecret(pair.controlKey), validSecret(passphrase)
            else { throw ServiceFailure.credentials }
            return pair
        } catch ServiceFailure.changed {
            throw ServiceFailure.changed
        } catch {
            throw ServiceFailure.credentials
        }
    }

    private struct Registration: Codable {
        let deviceID: String
        let launchedInstance: String?
    }

    private func registration() throws -> Registration? {
        do {
            guard let data = try store.load(key: identityKey) else { return nil }
            return try JSONDecoder().decode(Registration.self, from: data)
        } catch {
            throw ServiceFailure.credentials
        }
    }

    func checkDevice(_ device: String) throws {
        if let known = try registration(), known.deviceID != device { throw ServiceFailure.changed }
    }

    /// An authenticated attach can pin a device. Only a confirmed start
    /// records ownership of a process, including across app relaunches.
    func remember(_ endpoint: ServiceEndpoint) throws {
        let candidate = Registration(
            deviceID: endpoint.deviceID, launchedInstance: endpoint.started ? endpoint.instanceID : nil)
        var known = try registration()
        do {
            if known == nil {
                if try store.insert(JSONEncoder().encode(candidate), key: identityKey) { return }
                known = try registration()
            }
            guard let known else { throw ServiceFailure.credentials }
            guard known.deviceID == endpoint.deviceID else { throw ServiceFailure.changed }
            if endpoint.started {
                try store.replace(JSONEncoder().encode(candidate), key: identityKey)
            }
        } catch ServiceFailure.changed {
            throw ServiceFailure.changed
        } catch {
            throw ServiceFailure.credentials
        }
    }

    func requireOwnership(_ endpoint: ServiceEndpoint) throws {
        guard let known = try registration(), let original = known.launchedInstance else {
            throw ServiceFailure.denied
        }
        guard known.deviceID == endpoint.deviceID, original == endpoint.instanceID else {
            throw ServiceFailure.changed
        }
    }

    func grantKey(_ request: Data) -> String {
        "grant-" + key + "-" + SHA256.hash(data: request).hex
    }

    private func randomSecret() throws -> String {
        var bytes = [UInt8](repeating: 0, count: 32)
        guard SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes) == errSecSuccess else {
            throw ServiceFailure.credentials
        }
        return base64URL(Data(bytes))
    }

    private func base64URL(_ data: Data) -> String {
        data.base64EncodedString().replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: "=", with: "")
    }

    private func validSecret(_ value: String) -> Bool {
        let padded = value.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/") + "="
        guard let bytes = Data(base64Encoded: padded), bytes.count == 32 else { return false }
        return base64URL(bytes) == value
    }
}

extension SHA256.Digest {
    var hex: String { map { String(format: "%02x", $0) }.joined() }
}

extension ServiceProfile {
    func controlLine() throws -> Data {
        try privateLine(Credentials(controlKey: load().controlKey, passphrase: nil))
    }

    func checkPath() throws {
        guard url.isFileURL, url.baseURL == nil, url.path.hasPrefix("/"), url.path != "/",
            url.path == url.standardizedFileURL.path, !url.path.utf8.contains(0)
        else { throw ServiceFailure.invalidRequest }
        var part = url
        while part.path != "/" {
            // Darwin's /var and /tmp are system aliases. Reject redirected
            // app folders as well as redirects at the profile itself.
            if part.path != "/var", part.path != "/tmp",
                (try? FileManager.default.destinationOfSymbolicLink(atPath: part.path)) != nil
            {
                throw ServiceFailure.denied
            }
            part.deleteLastPathComponent()
        }
    }
}
