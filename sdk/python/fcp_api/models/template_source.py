from enum import StrEnum

class TemplateSource(StrEnum):
    AUTOMATIC = "automatic"
    DEVICE = "device"
    MODEL = "model"

    def __str__(self) -> str:
        return str(self.value)
