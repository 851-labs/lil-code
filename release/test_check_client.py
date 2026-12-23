"""Keep rehearsal tied to the packaged executable and mandatory Swift tests."""

from io import StringIO
import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import bundle
import check_client


class ClientTests(unittest.TestCase):
    def test_dev_isolation_and_update_safeguards_must_run(self):
        self.assertIn("LilCodeLiveTests.devNeverConstructsTheUpdateController()", check_client.LIVE)
        for name in ("onlyTheDistributionIDSelectsTheProductionProfile()",
                     "productionUpgradePreservesThePreviousProfile()",
                     "existingUsersSeeTheReconnectNoticeOnlyOnFirstRun()",
                     "independentMenusAndDefaults()",
                     "bothInstallationsRestoreTheirOwnSelectionsAndDraftsForTheSameScope()",
                     "simultaneousBundledHelpersReconnectAndRestartIndependently()"):
            self.assertIn("LilCodeLiveTests.InstallationTests." + name, check_client.LIVE)
        self.assertIn("LilCodeUpdatesTests.unconfiguredBuildsDevAndPixelbookStayOffline()",
                      check_client.UPDATES)

    def test_each_subscription_project_case_must_run(self):
        for case in (
            "RustConversationTests.projectChoiceAloneNeverGrantsAccess()",
            "RustConversationTests.accessDowngradeSurvivesRetriesAndStaleWindows()",
            "NativeIntegrationTests.subscriptionChangesAccessOnlyForTheSelectedProject()",
            "NativeIntegrationTests.managedServerEditsOnlyWithAnExplicitAPIAccount()",
            "ProviderSignInTests.cancellationReapsOnlyTheOwnedChildAndRemovesItsScratchDirectory()",
            "ProviderSignInTests.writableAndScriptExecutablesCannotLaunch()",
            "ProjectAccessTests.selectedFolderCannotBeReplacedBeforeRegistration()",
            "InstallationTests.previewBundlesArePrivateToTheirOwnInstallation()",
            "FirstLaunchTests.getStartedNeedsNoToolsOrAccountsAndOnlyExplicitNewWindowAddsAnEditor()",
            "SharedSidebarTests.readOnlyDirectoryFindsToolsProjectsAndRoutesToTheOriginalGrant()",
            "SharedSidebarTests.typingWhileSwitchingAccountsStaysInOneProjectWithoutSubmitting()",
            "SharedSidebarTests.projectBeforeFirstAccountRestoresMixedHistoryAndReplyAfterRestart()",
            "SharedSidebarTests.sidebarEditsReachBothWindowsImmediatelyAndPersistWithTheOriginalGrants()",
            "SharedSidebarTests.restoredRowsAcceptTheFirstClickBeforeTheSidebarStreamStarts()",
            "DraftWindowTests.earlyTypingDuringRestoreKeepsBothDraftsThroughAnotherLaunch()",
            "NativeIntegrationTests.twoLiveChatsKeepTheirOwnSessionAndContinuedTurn()",
            "SubscriptionAppTests.firstSendRequiresSignInAndPreservesSubscriptionScope()",
            "SubscriptionAppTests.oneClickOpensChatsAndIsolatesProjectDraftsAcrossWindows()",
            "ApplicationFlowTests.explicitAPIAccountReopensTrustedProjectThreadAndDraft()",
        ):
            self.assertIn("LilCodeLiveTests." + case, check_client.LIVE)

        cases = {}
        for test in check_client.LIVE:
            suite, name = test.rsplit(".", 1)
            cases[test] = f'<testcase classname="{suite}" name="{name}" time="1"/>'
        report = StringIO("<testsuite>" + "".join(cases.values()) + "</testsuite>")
        self.assertEqual(check_client.check_results(report, check_client.LIVE), len(cases))

        for name in ("codexChatGPTTrustedProjectWithBundledHelper()",
                     "codexChatGPTNewWorktreeWithBundledHelper()",
                     "claudeCodeTrustedProjectWithBundledHelper()",
                     "claudeCodeTrustedProjectWithScriptedServer()"):
            self.assertIn("LilCodeLiveTests.SubscriptionProjectTests." + name, cases)
        for required in sorted(check_client.LIVE):
            others = "".join(row for test, row in cases.items() if test != required)
            for outcome in ("missing", "skipped", "failure"):
                with self.subTest(case=required, outcome=outcome):
                    row = ""
                    if outcome != "missing":
                        row = cases[required].replace("/>", f"><{outcome}/></testcase>")
                    report = StringIO(f"<testsuite>{others}{row}</testsuite>")
                    with self.assertRaises(ValueError) as error:
                        check_client.check_results(report, check_client.LIVE)
                    self.assertIn(required, str(error.exception))

    def test_missing_skipped_incomplete_and_failed_cases_cannot_pass(self):
        with tempfile.TemporaryDirectory() as directory:
            report = Path(directory) / "results.xml"
            skipped = '<testcase classname="Live" name="optional()"><skipped/></testcase>'
            for body in ["", '<testcase classname="Live" name="required()"/>',
                         '<testcase classname="Live" name="required()" time="0"><skipped/></testcase>',
                         '<testcase classname="Live" name="required()" time="1"><failure>private</failure></testcase>']:
                report.write_text(f"<testsuite>{body}{skipped}</testsuite>")
                with self.assertRaises(ValueError) as error:
                    check_client.check_results(report, {"Live.required()"})
                self.assertNotIn("private", str(error.exception))
            body = '<testcase classname="Live" name="required()" time="1"/>'
            report.write_text(f"<testsuite>{body}{skipped}</testsuite>")
            self.assertEqual(check_client.check_results(report, {"Live.required()"}), 1)

    def test_failed_suite_reports_all_test_names_and_safe_locations_only(self):
        def event(name, line, failed=True):
            location = {"fileID": name, "filePath": "/private/file", "line": line}
            issue = {"isFailure": failed, "sourceLocation": location}
            return json.dumps({"payload": {"issue": issue, "messages": ["private"]}})

        with tempfile.TemporaryDirectory() as directory:
            events = Path(directory) / "events.jsonl"
            events.write_text("\n".join([
                event("LilCodeClientTests/TitleTests.swift", 34),
                event("LilCodeClientTests/TitleTests.swift", 34),
                event("LilCodeClientTests/../private.swift", 9),
                event("LilCodeClientTests/TitleTests.swift", "private"),
                event("LilCodeClientTests/Other.swift", 1, False),
                '{"payload":{}}', 'truncated private',
            ]))
            report = StringIO('<testsuite><testcase classname="A" name="one()">'
                              '<failure message="private"/></testcase>'
                              '<testcase classname="B" name="two()"><error/></testcase></testsuite>')
            with self.assertRaises(ValueError) as error:
                check_client.check_results(report, set(), events)
            self.assertEqual(str(error.exception),
                             "Failed Swift tests A.one(), B.two(), LilCodeClientTests/TitleTests.swift:34")

    @patch("check_client.helper.export_source")
    @patch("check_client.bundle.verify_package")
    def test_unreviewed_or_configured_packages_stop_before_export(self, verify, export):
        revision = "a" * 40
        for change in [dict(revision="b" * 40), dict(feedURL="https://preview.invalid/"),
                       dict(publicEDKey="unexpected")]:
            verify.return_value = dict(revision=revision, feedURL=None, publicEDKey=None) | change
            with self.assertRaises(ValueError):
                check_client.check(Path("unused"), revision)
        export.assert_not_called()

    @patch("check_client.run_suite")
    @patch("check_client.helper.build_env", return_value={"SDKROOT": "/sdk"})
    @patch("check_client.helper.export_source")
    @patch("check_client.bundle.verify_package")
    def test_only_the_live_suite_gets_the_verified_helper(self, verify, export, build, run):
        revision = "a" * 40
        verify.return_value = dict(revision=revision, feedURL=None, publicEDKey=None)
        with tempfile.TemporaryDirectory() as directory, patch.dict(
                os.environ, LIL_CODE_TEST_HELPER="wrong", PROVIDER_TOKEN="private"):
            package = Path(directory)
            binary = package / bundle.APP / bundle.HELPER
            binary.parent.mkdir(parents=True)
            binary.touch()
            check_client.check(package, revision)
            root = export.call_args.args[1]
            export.assert_called_once_with(revision, root)
            client, live, updates = run.call_args_list
            self.assertEqual(client.args[1:3], ("LilCodeClientTests", check_client.CLIENT))
            self.assertIn("LilCodeClientTests.MarkdownReplyTests.nativeSelectionCentersEachLineWithoutRaisingCopiedText()",
                          check_client.CLIENT)
            self.assertNotIn("LIL_CODE_TEST_HELPER", client.args[-1])
            self.assertEqual(live.args[1:3], ("LilCodeLiveTests", check_client.LIVE))
            self.assertEqual(live.args[-1]["LIL_CODE_TEST_HELPER"], str(binary.resolve()))
            self.assertNotIn("LIL_CODE_TEST_HELPER", updates.args[-1])
            for call in (client, live, updates):
                self.assertNotIn("PROVIDER_TOKEN", call.args[-1])
                self.assertEqual(Path(call.args[-1]["HOME"]).parent, root)
            self.assertFalse(root.exists())


if __name__ == "__main__":
    unittest.main()
