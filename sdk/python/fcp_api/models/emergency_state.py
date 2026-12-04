from enum import StrEnum

class EmergencyState(StrEnum):
    FAILED = "failed"
    REGISTERED = "registered"
    REGISTERING = "registering"
    UNREGISTERED = "unregistered"
    UNREGISTERING = "unregistering"

    def __str__(self) -> str:
        return str(self.value)
