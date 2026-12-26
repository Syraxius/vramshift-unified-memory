"""A fixed length sample is not evidence that an assistant finished its task."""
import hashlib
import unittest

from experiment.source_review import finished_chat


def example():
    return dict(choices=[dict(finish_reason="stop", message=dict(
        role="assistant", content="Use a common clock.", reasoning_content="private"))],
        usage=dict(prompt_tokens=10, completion_tokens=8, prompt_tokens_details=dict(cached_tokens=0)))


class FinishedChat(unittest.TestCase):
    def test_only_hash_the_visible_answer(self):
        self.assertEqual(finished_chat(example()), dict(
            digest=hashlib.sha256(b"Use a common clock.").hexdigest(),
            finish_reason="stop", answer_words=4, generated=8, prompt_tokens=10, cached_tokens=0))

    def test_reject_incomplete_or_ambiguous_output(self):
        for end in ("length", "tool_calls", None):
            response = example()
            response["choices"][0]["finish_reason"] = end
            with self.subTest(end=end), self.assertRaises(ValueError):
                finished_chat(response)
        for text in (None, "", "   "):
            response = example()
            response["choices"][0]["message"]["content"] = text
            with self.subTest(content=text), self.assertRaises(ValueError):
                finished_chat(response)
        response = example()
        response["choices"] *= 2
        with self.assertRaises(ValueError):
            finished_chat(response)

    def test_reject_reused_input_or_invalid_counts(self):
        for key, value in (("prompt_tokens_details", dict(cached_tokens=1)), ("prompt_tokens", 0),
                           ("completion_tokens", -1), ("completion_tokens", True)):
            response = example()
            response["usage"][key] = value
            with self.subTest(key=key), self.assertRaises(ValueError):
                finished_chat(response)
