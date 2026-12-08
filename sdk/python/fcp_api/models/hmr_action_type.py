from enum import StrEnum

class HmrActionType(StrEnum):
    ADD = "Add"
    MODIFY = "Modify"
    REMOVE = "Remove"
    REPLACE = "Replace"

    def __str__(self) -> str:
        return str(self.value)
