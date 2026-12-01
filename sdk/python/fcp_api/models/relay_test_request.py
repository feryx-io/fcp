from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast

if TYPE_CHECKING:
  from ..models.relay_input import RelayInput





T = TypeVar("T", bound="RelayTestRequest")



@_attrs_define
class RelayTestRequest:
    """ Send a test email to `to`.

        Attributes:
            to (str):
            relay (None | RelayInput | Unset):
     """

    to: str
    relay: None | RelayInput | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.relay_input import RelayInput # noqa: PLC0415
        to = self.to

        relay: dict[str, Any] | None | Unset
        if isinstance(self.relay, Unset):
            relay = UNSET
        elif isinstance(self.relay, RelayInput):
            relay = self.relay.to_dict()
        else:
            relay = self.relay


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "to": to,
        })
        if relay is not UNSET:
            field_dict["relay"] = relay

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.relay_input import RelayInput # noqa: PLC0415
        d = dict(src_dict)
        to = d.pop("to")

        def _parse_relay(data: object) -> None | RelayInput | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                relay_type_0 = RelayInput.from_dict(data)



                return relay_type_0
            except (TypeError, ValueError, AttributeError, KeyError):
                pass
            return cast(None | RelayInput | Unset, data)

        relay = _parse_relay(d.pop("relay", UNSET))


        relay_test_request = cls(
            to=to,
            relay=relay,
        )


        relay_test_request.additional_properties = d
        return relay_test_request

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
