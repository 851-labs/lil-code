"""Run pinned Mac client and update tests against a reviewed ad hoc package."""

import argparse
import re
import subprocess
import tempfile
import xml.etree.ElementTree as ET
from pathlib import Path

import bundle
import helper
from bundle import require
from package import verify_pin
from rehearse import environment

# Swift exits successfully when an opt-in test is skipped. Require the named
# scenarios without freezing the total number of tests in any target.
CLIENT = {
    "LilCodeClientTests.MarkdownReplyTests.nativeSelectionCentersEachLineWithoutRaisingCopiedText()",
    "LilCodeClientTests.MarkdownReplyTests.wrappedLinesHardBreaksAndListItemsShareOneBaselineInterval()",
    "LilCodeClientTests.MarkdownTableTests.labelsAndHorizontalRulesSpanTheReadingColumn()",
    "LilCodeClientTests.MarkdownTableTests.widerStreamedCellsKeepSelectionStylesAndClipboardColumns()",
    "LilCodeClientTests.TranscriptTests.scrollAndSelectionStayPutWhileReading()",
    "LilCodeClientTests.SidebarTests.groupingPreservesServerOrderAndDistinctProjectAndHostIdentities()",
    "LilCodeClientTests.SidebarTests.newThreadStaysAboveScrollingThreadsAndReturnsFocusToComposer()",
}
LIVE = {
    "LilCodeLiveTests.ServiceIntegrationTests.rustControllerSharesOneGrantAndSurvivesTheClient()",
    "LilCodeLiveTests.RustConversationTests.eventReconnectRefreshesTheMissedTurn()",
    "LilCodeLiveTests.RustConversationTests.cleanupSurvivesCancellationDuringAnActiveTurn()",
    "LilCodeLiveTests.RustConversationTests.scopedTurnsApprovalsAndSavedReview()",
    "LilCodeLiveTests.RustConversationTests.projectChoiceAloneNeverGrantsAccess()",
    "LilCodeLiveTests.RustConversationTests.accessDowngradeSurvivesRetriesAndStaleWindows()",
    "LilCodeLiveTests.NativeIntegrationTests.subscriptionRequiresSignInAndResumesTheOriginalThread()",
    "LilCodeLiveTests.NativeIntegrationTests.subscriptionChangesAccessOnlyForTheSelectedProject()",
    "LilCodeLiveTests.ProviderSignInTests.cancellationReapsOnlyTheOwnedChildAndRemovesItsScratchDirectory()",
    "LilCodeLiveTests.ProviderSignInTests.writableAndScriptExecutablesCannotLaunch()",
    "LilCodeLiveTests.ProjectAccessTests.selectedFolderCannotBeReplacedBeforeRegistration()",
    "LilCodeLiveTests.InstallationTests.previewBundlesArePrivateToTheirOwnInstallation()",
    "LilCodeLiveTests.FirstLaunchTests.getStartedNeedsNoToolsOrAccountsAndOnlyExplicitNewWindowAddsAnEditor()",
    "LilCodeLiveTests.SharedSidebarTests.readOnlyDirectoryFindsToolsProjectsAndRoutesToTheOriginalGrant()",
    "LilCodeLiveTests.SharedSidebarTests.typingWhileSwitchingAccountsStaysInOneProjectWithoutSubmitting()",
    "LilCodeLiveTests.SharedSidebarTests.projectBeforeFirstAccountRestoresMixedHistoryAndReplyAfterRestart()",
    "LilCodeLiveTests.SharedSidebarTests.sidebarEditsReachBothWindowsImmediatelyAndPersistWithTheOriginalGrants()",
    "LilCodeLiveTests.SharedSidebarTests.restoredRowsAcceptTheFirstClickBeforeTheSidebarStreamStarts()",
    "LilCodeLiveTests.DraftWindowTests.earlyTypingDuringRestoreKeepsBothDraftsThroughAnotherLaunch()",
    "LilCodeLiveTests.NativeIntegrationTests.twoLiveChatsKeepTheirOwnSessionAndContinuedTurn()",
    "LilCodeLiveTests.SubscriptionAppTests.firstSendRequiresSignInAndPreservesSubscriptionScope()",
    "LilCodeLiveTests.SubscriptionAppTests.oneClickOpensChatsAndIsolatesProjectDraftsAcrossWindows()",
    "LilCodeLiveTests.NativeIntegrationTests.managedServerEditsOnlyWithAnExplicitAPIAccount()",
    "LilCodeLiveTests.SubscriptionProjectTests.codexChatGPTTrustedProjectWithBundledHelper()",
    "LilCodeLiveTests.SubscriptionProjectTests.codexChatGPTNewWorktreeWithBundledHelper()",
    "LilCodeLiveTests.SubscriptionProjectTests.claudeCodeTrustedProjectWithBundledHelper()",
    "LilCodeLiveTests.SubscriptionProjectTests.claudeCodeTrustedProjectWithScriptedServer()",
    "LilCodeLiveTests.devNeverConstructsTheUpdateController()",
    "LilCodeLiveTests.InstallationTests.onlyTheDistributionIDSelectsTheProductionProfile()",
    "LilCodeLiveTests.InstallationTests.productionUpgradePreservesThePreviousProfile()",
    "LilCodeLiveTests.InstallationTests.existingUsersSeeTheReconnectNoticeOnlyOnFirstRun()",
    "LilCodeLiveTests.InstallationTests.independentMenusAndDefaults()",
    "LilCodeLiveTests.InstallationTests.bothInstallationsRestoreTheirOwnSelectionsAndDraftsForTheSameScope()",
    "LilCodeLiveTests.InstallationTests.simultaneousBundledHelpersReconnectAndRestartIndependently()",
    "LilCodeLiveTests.WindowFlowTests.editorSendsServerIDsAndRestoresSelectionAcrossRestart()",
    "LilCodeLiveTests.WindowFlowTests.worktreeAndTypingDuringSubmissionKeepNewerInput()",
    "LilCodeLiveTests.InstallSafetyTests.ordinaryQuitPreservesTurnsAndApprovalsWhileUpdatesWait()",
    "LilCodeLiveTests.InstallSafetyTests.atomicStopRefusesAnotherClientsTerminalThenSavesAllWindows()",
    "LilCodeLiveTests.InstallSafetyTests.externalSessionNeverStopsTheOwnerAndRevocationRetainsInput()",
    "LilCodeLiveTests.ApplicationFlowTests.menuWindowsReconnectTogetherAndRespectLastWindowVeto()",
    "LilCodeLiveTests.ApplicationFlowTests.explicitAPIAccountReopensTrustedProjectThreadAndDraft()",
}
UPDATES = {
    "LilCodeUpdatesTests.unconfiguredBuildsDevAndPixelbookStayOffline()",
    "LilCodeUpdatesTests.busyVetoCancelsReadyOrResumedInstallerAndAllowsExplicitRetry(reason:)",
    "LilCodeUpdatesTests.abortedInstallReleasesEachPreparedWorkspaceExactlyOnce()",
}


def check_results(report, required):
    passed = set()
    for case in ET.parse(report).iter("testcase"):
        test = case.get("classname", "") + "." + case.get("name", "")
        if case.find("failure") is not None or case.find("error") is not None:
            # Never forward assertion payloads, CLI diagnostics or profile data.
            name = test if re.fullmatch(r"[A-Za-z0-9_.():]+", test) else "(invalid name)"
            raise ValueError("Failed Swift test " + name)
        if case.find("skipped") is None and "time" in case.attrib:
            passed.add(test)
    require(required <= passed, "Missing or skipped Swift tests " + ", ".join(sorted(required - passed)))
    return len(passed)


def run_suite(package, target, expected, env):
    verify_pin(package)
    report = Path(env["HOME"]) / (target + ".xml")
    print(f"Building and running {target}", flush=True)
    result = subprocess.run(
        ["/usr/bin/xcrun", "swift", "test", "--force-resolved-versions", "--disable-netrc",
         "--disable-keychain", "--disable-xctest", "--no-parallel", "-j", "2",
         "--filter", target, "--xunit-output", report],
        cwd=package, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
        stderr=subprocess.STDOUT,
    )
    require(report.is_file(), f"No Swift test report for {target}. Check dependencies and compilation.")
    count = check_results(report, expected)
    require(result.returncode == 0, f"{target} exited with status {result.returncode}")
    print(f"{target} passed {count} tests, including all required cases", flush=True)


def check(package: Path, revision: str):
    manifest = bundle.verify_package(package)
    require(manifest["revision"] == revision, "Package does not match the reviewed revision")
    require(manifest["feedURL"] is None and manifest["publicEDKey"] is None,
            "Use an unconfigured rehearsal build")
    executable = (package / bundle.APP / bundle.HELPER).resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="lil-code-client-") as directory:
        root = Path(directory).resolve()
        helper.export_source(revision, root)
        home = root / "home"
        home.mkdir(mode=0o700)
        build = helper.build_env(root)
        env = dict(environment(home), GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL="/dev/null",
                   GIT_TERMINAL_PROMPT="0", SDKROOT=build["SDKROOT"])
        if "DEVELOPER_DIR" in build:
            env["DEVELOPER_DIR"] = build["DEVELOPER_DIR"]
        macos = root / "macos"
        run_suite(macos, "LilCodeClientTests", CLIENT, env)
        run_suite(macos, "LilCodeLiveTests", LIVE, dict(env, LIL_CODE_TEST_HELPER=str(executable)))
        run_suite(macos / "Packages/LilCodeUpdates", "LilCodeUpdatesTests", UPDATES, env)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--revision", required=True, help="full reviewed commit ID")
    parser.add_argument("--package", type=Path, required=True)
    try:
        check(**vars(parser.parse_args()))
    except (OSError, ValueError, ET.ParseError, subprocess.CalledProcessError) as error:
        parser.error(str(error))
