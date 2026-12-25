"""Run pinned Mac client and update tests against a reviewed ad hoc package."""

import argparse
import json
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
    "MisoClientTests.MarkdownReplyTests.nativeSelectionCentersEachLineWithoutRaisingCopiedText()",
    "MisoClientTests.MarkdownReplyTests.wrappedLinesHardBreaksAndListItemsShareOneBaselineInterval()",
    "MisoClientTests.MarkdownTableTests.labelsAndHorizontalRulesSpanTheReadingColumn()",
    "MisoClientTests.MarkdownTableTests.widerStreamedCellsKeepSelectionStylesAndClipboardColumns()",
    "MisoClientTests.TranscriptTests.scrollAndSelectionStayPutWhileReading()",
    "MisoClientTests.SidebarTests.groupingPreservesServerOrderAndDistinctProjectAndHostIdentities()",
    "MisoClientTests.SidebarTests.newThreadStaysAboveScrollingThreadsAndReturnsFocusToComposer()",
}
LIVE = {
    "MisoLiveTests.ServiceIntegrationTests.rustControllerSharesOneGrantAndSurvivesTheClient()",
    "MisoLiveTests.RustConversationTests.eventReconnectRefreshesTheMissedTurn()",
    "MisoLiveTests.RustConversationTests.cleanupSurvivesCancellationDuringAnActiveTurn()",
    "MisoLiveTests.RustConversationTests.scopedTurnsApprovalsAndSavedReview()",
    "MisoLiveTests.RustConversationTests.projectChoiceAloneNeverGrantsAccess()",
    "MisoLiveTests.RustConversationTests.accessDowngradeSurvivesRetriesAndStaleWindows()",
    "MisoLiveTests.NativeIntegrationTests.subscriptionRequiresSignInAndResumesTheOriginalThread()",
    "MisoLiveTests.NativeIntegrationTests.subscriptionChangesAccessOnlyForTheSelectedProject()",
    "MisoLiveTests.ProviderSignInTests.cancellationReapsOnlyTheOwnedChildAndRemovesItsScratchDirectory()",
    "MisoLiveTests.ProviderSignInTests.writableAndScriptExecutablesCannotLaunch()",
    "MisoLiveTests.ProjectAccessTests.selectedFolderCannotBeReplacedBeforeRegistration()",
    "MisoLiveTests.InstallationTests.previewBundlesArePrivateToTheirOwnInstallation()",
    "MisoLiveTests.FirstLaunchTests.getStartedNeedsNoToolsOrAccountsAndOnlyExplicitNewWindowAddsAnEditor()",
    "MisoLiveTests.SharedSidebarTests.readOnlyDirectoryFindsToolsProjectsAndRoutesToTheOriginalGrant()",
    "MisoLiveTests.SharedSidebarTests.typingWhileSwitchingAccountsStaysInOneProjectWithoutSubmitting()",
    "MisoLiveTests.SharedSidebarTests.projectBeforeFirstAccountRestoresMixedHistoryAndReplyAfterRestart()",
    "MisoLiveTests.SharedSidebarTests.sidebarEditsReachBothWindowsImmediatelyAndPersistWithTheOriginalGrants()",
    "MisoLiveTests.SharedSidebarTests.restoredRowsAcceptTheFirstClickBeforeTheSidebarStreamStarts()",
    "MisoLiveTests.DraftWindowTests.earlyTypingDuringRestoreKeepsBothDraftsThroughAnotherLaunch()",
    "MisoLiveTests.NativeIntegrationTests.twoLiveChatsKeepTheirOwnSessionAndContinuedTurn()",
    "MisoLiveTests.SubscriptionAppTests.firstSendRequiresSignInAndPreservesSubscriptionScope()",
    "MisoLiveTests.SubscriptionAppTests.oneClickOpensChatsAndIsolatesProjectDraftsAcrossWindows()",
    "MisoLiveTests.NativeIntegrationTests.managedServerEditsOnlyWithAnExplicitAPIAccount()",
    "MisoLiveTests.SubscriptionProjectTests.codexChatGPTTrustedProjectWithBundledHelper()",
    "MisoLiveTests.SubscriptionProjectTests.codexChatGPTNewWorktreeWithBundledHelper()",
    "MisoLiveTests.SubscriptionProjectTests.claudeCodeTrustedProjectWithBundledHelper()",
    "MisoLiveTests.SubscriptionProjectTests.claudeCodeTrustedProjectWithScriptedServer()",
    "MisoLiveTests.devNeverConstructsTheUpdateController()",
    "MisoLiveTests.InstallationTests.onlyTheDistributionIDSelectsTheProductionProfile()",
    "MisoLiveTests.InstallationTests.productionUpgradePreservesThePreviousProfile()",
    "MisoLiveTests.InstallationTests.existingUsersSeeTheReconnectNoticeOnlyOnFirstRun()",
    "MisoLiveTests.InstallationTests.independentMenusAndDefaults()",
    "MisoLiveTests.InstallationTests.bothInstallationsRestoreTheirOwnSelectionsAndDraftsForTheSameScope()",
    "MisoLiveTests.InstallationTests.simultaneousBundledHelpersReconnectAndRestartIndependently()",
    "MisoLiveTests.WindowFlowTests.editorSendsServerIDsAndRestoresSelectionAcrossRestart()",
    "MisoLiveTests.WindowFlowTests.worktreeAndTypingDuringSubmissionKeepNewerInput()",
    "MisoLiveTests.InstallSafetyTests.ordinaryQuitPreservesTurnsAndApprovalsWhileUpdatesWait()",
    "MisoLiveTests.InstallSafetyTests.atomicStopRefusesAnotherClientsTerminalThenSavesAllWindows()",
    "MisoLiveTests.InstallSafetyTests.externalSessionNeverStopsTheOwnerAndRevocationRetainsInput()",
    "MisoLiveTests.ApplicationFlowTests.menuWindowsReconnectTogetherAndRespectLastWindowVeto()",
    "MisoLiveTests.ApplicationFlowTests.explicitAPIAccountReopensTrustedProjectThreadAndDraft()",
}
UPDATES = {
    "MisoUpdatesTests.unconfiguredBuildsDevAndPixelbookStayOffline()",
    "MisoUpdatesTests.busyVetoCancelsReadyOrResumedInstallerAndAllowsExplicitRetry(reason:)",
    "MisoUpdatesTests.abortedInstallReleasesEachPreparedWorkspaceExactlyOnce()",
}


def failure_locations(events):
    """Extract source references only. Messages and file paths can contain private data."""
    locations = set()
    if events is None or not events.is_file():
        return locations
    with events.open("rb") as stream:
        for row in stream:
            try:
                issue = json.loads(row)["payload"]["issue"]
                if issue.get("isFailure") is not True:
                    continue
                source = issue["sourceLocation"]
                file_id, line = source["fileID"], source["line"]
                if (re.fullmatch(r"Miso(?:Client|Live|Updates)Tests/[A-Za-z0-9_]+\.swift", file_id)
                        and type(line) is int and 0 < line < 1_000_000):
                    locations.add(f"{file_id}:{line}")
            except (ValueError, TypeError, KeyError, AttributeError):
                continue
    return locations


def check_results(report, required, events=None):
    passed = set()
    failed = set()
    for case in ET.parse(report).iter("testcase"):
        test = case.get("classname", "") + "." + case.get("name", "")
        if case.find("failure") is not None or case.find("error") is not None:
            # Never forward assertion payloads, CLI diagnostics or profile data.
            name = test if re.fullmatch(r"[A-Za-z0-9_.():]+", test) else "(invalid name)"
            failed.add(name)
        elif case.find("skipped") is None and "time" in case.attrib:
            passed.add(test)
    if failed:
        details = sorted(failed) + sorted(failure_locations(events))
        raise ValueError("Failed Swift tests " + ", ".join(details))
    require(required <= passed, "Missing or skipped Swift tests " + ", ".join(sorted(required - passed)))
    return len(passed)


def run_suite(package, target, expected, env):
    verify_pin(package)
    report = Path(env["HOME"]) / (target + ".xml")
    events = report.with_suffix(".jsonl")
    print(f"Building and running {target}", flush=True)
    result = subprocess.run(
        ["/usr/bin/xcrun", "swift", "test", "--force-resolved-versions", "--disable-netrc",
         "--disable-keychain", "--disable-xctest", "--no-parallel", "-j", "2",
         "--filter", target, "--xunit-output", report, "--event-stream-output-path", events],
        cwd=package, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
        stderr=subprocess.STDOUT,
    )
    require(report.is_file(), f"No Swift test report for {target}. Check dependencies and compilation.")
    count = check_results(report, expected, events)
    require(result.returncode == 0, f"{target} exited with status {result.returncode}")
    print(f"{target} passed {count} tests, including all required cases", flush=True)


def check(package: Path, revision: str):
    manifest = bundle.verify_package(package)
    require(manifest["revision"] == revision, "Package does not match the reviewed revision")
    require(manifest["feedURL"] is None and manifest["publicEDKey"] is None,
            "Use an unconfigured rehearsal build")
    executable = (package / bundle.APP / bundle.HELPER).resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="miso-client-") as directory:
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
        run_suite(macos, "MisoClientTests", CLIENT, env)
        run_suite(macos, "MisoLiveTests", LIVE, dict(env, MISO_TEST_HELPER=str(executable)))
        run_suite(macos / "Packages/MisoUpdates", "MisoUpdatesTests", UPDATES, env)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--revision", required=True, help="full reviewed commit ID")
    parser.add_argument("--package", type=Path, required=True)
    try:
        check(**vars(parser.parse_args()))
    except (OSError, ValueError, ET.ParseError, subprocess.CalledProcessError) as error:
        parser.error(str(error))
