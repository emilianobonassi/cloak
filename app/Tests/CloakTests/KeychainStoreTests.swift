import CloakControl
import Security
import Testing

@Suite("KeychainStore Delete Status Combination")
struct KeychainStoreTests {
    @Test("Legacy keychain delete errors fail regardless of Data Protection delete success")
    func deleteFailsOnLegacyErrorEvenWhenDataProtectionSucceeded() {
        #expect(KeychainStore.resolveDeleteStatus(dpStatus: errSecSuccess, legacyStatus: errSecAuthFailed) == errSecAuthFailed)
        #expect(KeychainStore.resolveDeleteStatus(dpStatus: errSecSuccess, legacyStatus: errSecInteractionNotAllowed) == errSecInteractionNotAllowed)
        #expect(KeychainStore.resolveDeleteStatus(dpStatus: errSecItemNotFound, legacyStatus: errSecAuthFailed) == errSecAuthFailed)
        #expect(KeychainStore.resolveDeleteStatus(dpStatus: errSecAuthFailed, legacyStatus: errSecSuccess) == errSecAuthFailed)

        #expect(KeychainStore.resolveDeleteStatus(dpStatus: errSecSuccess, legacyStatus: errSecSuccess) == errSecSuccess)
        #expect(KeychainStore.resolveDeleteStatus(dpStatus: errSecSuccess, legacyStatus: errSecItemNotFound) == errSecSuccess)
        #expect(KeychainStore.resolveDeleteStatus(dpStatus: errSecSuccess, legacyStatus: errSecNoSuchKeychain) == errSecSuccess)
        #expect(KeychainStore.resolveDeleteStatus(dpStatus: errSecItemNotFound, legacyStatus: errSecSuccess) == errSecSuccess)
        #expect(KeychainStore.resolveDeleteStatus(dpStatus: errSecItemNotFound, legacyStatus: errSecItemNotFound) == errSecSuccess)
        #expect(KeychainStore.resolveDeleteStatus(dpStatus: errSecItemNotFound, legacyStatus: errSecNoSuchKeychain) == errSecNoSuchKeychain)
    }
}
