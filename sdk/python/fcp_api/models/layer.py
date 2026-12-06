from enum import StrEnum

class Layer(StrEnum):
    NODE = "node"
    PLATFORM = "platform"
    SERVICE = "service"

    def __str__(self) -> str:
        return str(self.value)
