from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..models.speech_purpose import SpeechPurpose
from typing import cast

if TYPE_CHECKING:
  from ..models.platform_speech_provider_request_entry import PlatformSpeechProviderRequestEntry





T = TypeVar("T", bound="PlatformSpeechProviderRequest")



@_attrs_define
class PlatformSpeechProviderRequest:
    """ A platform speech provider, whole. `entry` is the file's table for it
    with its `type` (no `name`): `{"type": "openai", "api_key": "…", "model":
    "tts-1"}`. On a `PUT`, a secret field left out keeps the one there, and
    an empty string clears it.

        Attributes:
            purpose (SpeechPurpose): What a platform provider does: speak (`[[tts.providers]]`) or hear
                (`[stt.providers.<name>]`).
            name (str):
            entry (PlatformSpeechProviderRequestEntry):
     """

    purpose: SpeechPurpose
    name: str
    entry: PlatformSpeechProviderRequestEntry





    def to_dict(self) -> dict[str, Any]:
        from ..models.platform_speech_provider_request_entry import PlatformSpeechProviderRequestEntry # noqa: PLC0415
        purpose = self.purpose.value

        name = self.name

        entry = self.entry.to_dict()


        field_dict: dict[str, Any] = {}

        field_dict.update({
            "purpose": purpose,
            "name": name,
            "entry": entry,
        })

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.platform_speech_provider_request_entry import PlatformSpeechProviderRequestEntry # noqa: PLC0415
        d = dict(src_dict)
        purpose = SpeechPurpose(d.pop("purpose"))




        name = d.pop("name")

        entry = PlatformSpeechProviderRequestEntry.from_dict(d.pop("entry"))




        platform_speech_provider_request = cls(
            purpose=purpose,
            name=name,
            entry=entry,
        )

        return platform_speech_provider_request

