"""Fixed, public inputs for a multi-file code review during a render."""
import hashlib
from pathlib import Path


FILES = ("auto_servers.py", "auto_fanout.py", "auto_performance.py")


def source_prompt():
    root = Path(__file__).resolve().parent
    sources = [f"--- {name} ---\n" + (root / name).read_text(encoding="utf-8") for name in FILES]
    return ("Review the following three Python files as a performance engineer.\n"
            + "\n".join(sources)
            + "\nWhat could bias a comparison between sequential and concurrent requests? "
              "Point to one function and give one concrete improvement to the measurement. "
              "Answer in under 90 words.\nReview:\n")


def finished_chat(response):
    """Count only a final, visible answer. Never save internal reasoning or text."""
    choices = response["choices"]
    if len(choices) != 1 or choices[0].get("finish_reason") != "stop":
        raise ValueError("Chat did not stop naturally")
    message = choices[0]["message"]
    answer = message.get("content")
    if message.get("role") != "assistant" or not isinstance(answer, str) or not answer.strip():
        raise ValueError("Missing final assistant answer")
    usage = response["usage"]
    counts = (usage["prompt_tokens"], usage["completion_tokens"])
    if any(type(n) is not int or n <= 0 for n in counts):
        raise ValueError("Invalid chat token counts")
    if usage["prompt_tokens_details"]["cached_tokens"] != 0:
        raise ValueError("Prompt cache reused")
    return dict(digest=hashlib.sha256(answer.encode()).hexdigest(), finish_reason="stop",
                prompt_tokens=counts[0], generated=counts[1], cached_tokens=0,
                answer_words=len(answer.split()))
