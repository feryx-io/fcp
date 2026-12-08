from enum import StrEnum

class HmrDirection(StrEnum):
    BOTH = "Both"
    EGRESS = "Egress"
    INGRESS = "Ingress"

    def __str__(self) -> str:
        return str(self.value)
