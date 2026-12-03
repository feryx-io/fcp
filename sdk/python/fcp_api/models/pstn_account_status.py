from enum import StrEnum

class PstnAccountStatus(StrEnum):
    FAILING = "failing"
    OK = "ok"
    UNCHECKED = "unchecked"

    def __str__(self) -> str:
        return str(self.value)
