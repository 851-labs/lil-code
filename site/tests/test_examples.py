"""Exercise the two standalone scripts with in-memory replies and no credentials."""

import io
import sys
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "public" / "examples"))
import mcp_stdio
import review


class Bridge(unittest.TestCase):
    def test_bridge_lists_only_selected_tools_on_the_selected_server(self):
        echo = {"name": "echo", "inputSchema": {"type": "object"}}
        catalog = {"servers": [
            {"serverId": "s1", "tools": [{**echo, "_meta": "private"}, {"name": "other"}]},
            {"serverId": "s2", "tools": [echo]},
        ]}
        with patch.multiple(mcp_stdio, project="p1", server="s1", selected=["echo"], create=True), \
             patch.object(mcp_stdio, "post", return_value=catalog) as post:
            self.assertEqual(mcp_stdio.listed_tools(), [echo])
            post.assert_called_once_with("mcp.list", projectId="p1")


class Reviewer(unittest.TestCase):
    def setUp(self):
        self.grant = {"clientId": "c1", "projectId": "p1", "scopes": ["read", "approve"]}
        self.pending = {
            "threadId": "t1", "turnId": "u1", "approvalId": "a1", "scope": "once",
            "choices": ["allowOnce", "deny"], "action": {"kind": "demo"},
        }
        self.snapshot = {
            "seq": 1, "pending": [self.pending],
            "thread": {"projectId": "p1", "ownerId": "d1", "threadId": "t1",
                       "turnId": "u1", "status": "waiting"},
        }
        self.decisions = []

    def call(self, method, **params):
        if method == "approval.respond":
            self.decisions.append(params)
            return {"ok": True}
        return {
            "server.hello": {"version": 1, "capabilities": ["sse"], "deviceId": "d1"},
            "client.current": self.grant,
            "thread.read": self.snapshot,
        }[method]

    def follow(self, answer=None, interactive=True):
        prompt = Mock(return_value=answer) if answer is not None else Mock(side_effect=AssertionError)
        with patch.object(review, "call", self.call), patch.object(review, "refreshes", return_value=[1, 2]), \
             patch("builtins.input", prompt), redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
            review.follow("t1", interactive)

    def test_read_only_mode_never_prompts(self):
        self.grant["scopes"] = ["read"]
        self.follow(interactive=False)
        self.assertEqual(self.decisions, [])

    def test_reviewer_refuses_broad_access_and_unrecognized_actions(self):
        for change in ({"clientId": "owner"}, {"projectId": None}, {"scopes": ["read", "approve", "run"]}):
            with patch.dict(self.grant, change), self.assertRaises(SystemExit):
                self.follow()
        for change in ({"turnId": "u2"}, {"scope": "always"}, {"action": None}, {"action": {"kind": "other"}}):
            with patch.dict(self.pending, change), self.assertRaises(SystemExit):
                self.follow()
        self.assertEqual(self.decisions, [])

    def test_only_an_explicit_decision_is_sent_once_per_snapshot(self):
        for answer in ("", "yes"):
            with self.assertRaises(SystemExit):
                self.follow(answer)
        self.assertEqual(self.decisions, [])
        for answer in ("deny", "allowOnce"):
            self.follow(answer)
            self.assertEqual(len(self.decisions), 1)
            decision = self.decisions.pop()
            self.assertTrue(decision.pop("requestId"))
            self.assertEqual(decision, {
                "threadId": "t1", "turnId": "u1", "approvalId": "a1", "decision": answer,
            })


if __name__ == "__main__":
    unittest.main()
