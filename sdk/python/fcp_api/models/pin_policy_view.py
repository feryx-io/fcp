from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from typing import cast

if TYPE_CHECKING:
  from ..models.voicemail_pin_policy import VoicemailPinPolicy





T = TypeVar("T", bound="PinPolicyView")



@_attrs_define
class PinPolicyView:
    """ A tenant's PIN policy, and whether it is the platform's.

        Attributes:
            policy (VoicemailPinPolicy): What a tenant (or the platform, by default) asks of a voicemail PIN.
            inherited (bool): The tenant has none of its own: this is the platform's.
     """

    policy: VoicemailPinPolicy
    inherited: bool
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.voicemail_pin_policy import VoicemailPinPolicy # noqa: PLC0415
        policy = self.policy.to_dict()

        inherited = self.inherited


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "policy": policy,
            "inherited": inherited,
        })

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.voicemail_pin_policy import VoicemailPinPolicy # noqa: PLC0415
        d = dict(src_dict)
        policy = VoicemailPinPolicy.from_dict(d.pop("policy"))




        inherited = d.pop("inherited")

        pin_policy_view = cls(
            policy=policy,
            inherited=inherited,
        )


        pin_policy_view.additional_properties = d
        return pin_policy_view

    @property
    def additional_keys(self) -> list[str]:
        return list(self.additional_properties.keys())

    def __getitem__(self, key: str) -> Any:
        return self.additional_properties[key]

    def __setitem__(self, key: str, value: Any) -> None:
        self.additional_properties[key] = value

    def __delitem__(self, key: str) -> None:
        del self.additional_properties[key]

    def __contains__(self, key: str) -> bool:
        return key in self.additional_properties
